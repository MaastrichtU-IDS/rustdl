//! Canaries for black-box justification (find-one / find-all).
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::justify::{
    Entailment, Justification, PreparedJustifier, entails, find_all_justifications,
    find_one_justification, logical_axioms, ontology_from,
};
use std::io::Cursor;

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!("Prefix(:=<http://t/>)\nOntology(<http://t/o>\n{body}\n)\n");
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    o
}

#[test]
fn entails_subclassof_chain() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C)",
    );
    assert!(
        entails(
            &o,
            &Entailment::SubClassOf {
                sub: "http://t/A".into(),
                sup: "http://t/C".into()
            }
        )
        .unwrap()
    );
    assert!(
        !entails(
            &o,
            &Entailment::SubClassOf {
                sub: "http://t/C".into(),
                sup: "http://t/A".into()
            }
        )
        .unwrap()
    );
}

#[test]
fn entails_disjoint_via_probe() {
    let o = onto("Declaration(Class(:B)) Declaration(Class(:C))\nDisjointClasses(:B :C)");
    assert!(
        entails(
            &o,
            &Entailment::DisjointClasses {
                a: "http://t/B".into(),
                b: "http://t/C".into()
            }
        )
        .unwrap()
    );
    let o2 = onto("Declaration(Class(:B)) Declaration(Class(:C))");
    assert!(
        !entails(
            &o2,
            &Entailment::DisjointClasses {
                a: "http://t/B".into(),
                b: "http://t/C".into()
            }
        )
        .unwrap()
    );
}

#[test]
fn partition_and_rebuild() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C)",
    );
    let (fixed, candidates) = logical_axioms(&o);
    assert_eq!(candidates.len(), 2, "two SubClassOf axioms are candidates");
    assert!(
        fixed.len() >= 3,
        "declarations are fixed; got {}",
        fixed.len()
    );
    let rebuilt = ontology_from(&fixed, &candidates);
    assert!(
        entails(
            &rebuilt,
            &Entailment::SubClassOf {
                sub: "http://t/A".into(),
                sup: "http://t/C".into()
            }
        )
        .unwrap()
    );
    let rebuilt1 = ontology_from(&fixed, &candidates[..1]);
    assert!(
        !entails(
            &rebuilt1,
            &Entailment::SubClassOf {
                sub: "http://t/A".into(),
                sup: "http://t/C".into()
            }
        )
        .unwrap()
    );
}

fn dbgset(j: &Justification<RcStr>) -> std::collections::BTreeSet<String> {
    j.axioms.iter().map(|c| format!("{c:?}")).collect()
}

#[test]
fn find_one_subclassof_exact() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:Z))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:Z :C)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("entailed");
    assert_eq!(
        j.axioms.len(),
        2,
        "minimal = {{A⊑B, B⊑C}}; got {:?}",
        dbgset(&j)
    );
    assert!(j.minimal_guaranteed, "EL ⇒ minimality guaranteed");
    let (fixed, _) = owl_dl_reasoner::justify::logical_axioms(&o);
    assert!(
        entails(
            &owl_dl_reasoner::justify::ontology_from(&fixed, &j.axioms),
            &q
        )
        .unwrap(),
        "justification must re-entail"
    );
    // Minimal: removing ANY single axiom must break entailment.
    for i in 0..j.axioms.len() {
        let reduced: Vec<_> = j
            .axioms
            .iter()
            .enumerate()
            .filter(|(idx, _)| *idx != i)
            .map(|(_, c)| c.clone())
            .collect();
        assert!(
            !entails(
                &owl_dl_reasoner::justify::ontology_from(&fixed, &reduced),
                &q
            )
            .unwrap(),
            "removing axiom {i} must break entailment (genuine minimality)"
        );
    }
}

#[test]
fn find_one_not_entailed_is_none() {
    let o = onto("Declaration(Class(:A)) Declaration(Class(:B))");
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/B".into(),
    };
    assert!(find_one_justification(&o, &q).unwrap().is_none());
}

#[test]
fn find_one_unsat() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B))\n\
                  DisjointClasses(:A :B) SubClassOf(:A :B)",
    );
    let q = Entailment::Unsatisfiable {
        class: "http://t/A".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("A unsat");
    assert_eq!(j.axioms.len(), 2, "got {:?}", dbgset(&j));
}

#[test]
fn find_one_equivalent() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B))\n\
                  SubClassOf(:A :B) SubClassOf(:B :A)",
    );
    let q = Entailment::EquivalentClasses {
        a: "http://t/A".into(),
        b: "http://t/B".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("A≡B");
    assert_eq!(
        j.axioms.len(),
        2,
        "both SubClassOf needed; got {:?}",
        dbgset(&j)
    );
}

#[test]
fn find_one_disjoint() {
    // DisjointClasses(A,B) entailment justification = {DisjointClasses(A,B)};
    // the C⊑A,C⊑B noise must be excluded.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                  DisjointClasses(:A :B) SubClassOf(:C :A) SubClassOf(:C :B)",
    );
    let q = Entailment::DisjointClasses {
        a: "http://t/A".into(),
        b: "http://t/B".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("A,B disjoint");
    assert_eq!(
        j.axioms.len(),
        1,
        "only DisjointClasses(A,B); got {:?}",
        dbgset(&j)
    );
}

#[test]
fn find_one_instance_of() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(NamedIndividual(:x))\n\
                  SubClassOf(:A :B) ClassAssertion(:A :x)",
    );
    let q = Entailment::InstanceOf {
        individual: "http://t/x".into(),
        class: "http://t/B".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("x:B");
    assert_eq!(
        j.axioms.len(),
        2,
        "ClassAssertion(A,x) + A⊑B; got {:?}",
        dbgset(&j)
    );
}

#[test]
fn find_one_inconsistent() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(NamedIndividual(:x))\n\
                  SubClassOf(:A <http://www.w3.org/2002/07/owl#Nothing>) ClassAssertion(:A :x)",
    );
    let q = Entailment::Inconsistent;
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("inconsistent");
    assert_eq!(j.axioms.len(), 2, "A⊑⊥ + A(x); got {:?}", dbgset(&j));
}

#[test]
fn find_one_inconsistent_functional_merge_saturation() {
    // The family-kernel pattern the saturation-only oracle accelerates:
    // x:C, C ⊑ ∃hasSex.Male ⊓ ∃hasSex.Female, Functional(hasSex),
    // Disjoint(Male,Female) ⇒ x's single hasSex-value is both Male and Female
    // ⇒ ⊥. Detected by the saturator's functional-merge of ∃-markers — so the
    // oracle runs saturation-only (no wedge) on every QuickXplain sub-check.
    let o = onto(
        "Declaration(Class(:C)) Declaration(Class(:Male)) Declaration(Class(:Female))\n\
         Declaration(ObjectProperty(:hasSex)) Declaration(NamedIndividual(:x))\n\
         SubClassOf(:C ObjectIntersectionOf(ObjectSomeValuesFrom(:hasSex :Male) \
                                            ObjectSomeValuesFrom(:hasSex :Female)))\n\
         FunctionalObjectProperty(:hasSex)\n\
         DisjointClasses(:Male :Female)\n\
         ClassAssertion(:C :x)",
    );
    let q = Entailment::Inconsistent;
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("inconsistent");
    // All four logical axioms are load-bearing (drop any ⇒ consistent).
    assert_eq!(j.axioms.len(), 4, "got {:?}", dbgset(&j));
    // SOUNDNESS (the sacred gate): the returned core must genuinely entail ⊥.
    let (fixed, _) = logical_axioms(&o);
    let core_onto = ontology_from(&fixed, &j.axioms);
    assert!(
        !owl_dl_reasoner::is_consistent(&core_onto).unwrap(),
        "justification core must genuinely be inconsistent"
    );
}

#[test]
fn find_one_inconsistent_none_when_consistent() {
    // Same shape WITHOUT disjointness ⇒ consistent ⇒ no justification. Guards
    // the FP direction: the saturation oracle must never fabricate a conflict.
    let o = onto(
        "Declaration(Class(:C)) Declaration(Class(:Male)) Declaration(Class(:Female))\n\
         Declaration(ObjectProperty(:hasSex)) Declaration(NamedIndividual(:x))\n\
         SubClassOf(:C ObjectIntersectionOf(ObjectSomeValuesFrom(:hasSex :Male) \
                                            ObjectSomeValuesFrom(:hasSex :Female)))\n\
         FunctionalObjectProperty(:hasSex)\n\
         ClassAssertion(:C :x)",
    );
    assert!(
        find_one_justification(&o, &Entailment::Inconsistent)
            .unwrap()
            .is_none(),
        "consistent ontology must yield no inconsistency justification"
    );
}

#[test]
fn sroiq_flags_minimality_not_guaranteed() {
    // Disjunction ⇒ out of EL/Horn ⇒ minimal_guaranteed = false.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                  SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:B :C) SubClassOf(:C :B)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/B".into(),
    };
    if let Some(j) = find_one_justification(&o, &q).unwrap() {
        assert!(
            !j.minimal_guaranteed,
            "disjunction ⇒ out-of-fragment ⇒ minimality not guaranteed (fragment={:?})",
            j.fragment
        );
    }
}

#[test]
fn find_all_two_independent_derivations() {
    // A⊑C via A⊑B,B⊑C AND via A⊑D,D⊑C → two minimal justifications.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:A :D) SubClassOf(:D :C)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    let all = find_all_justifications(&o, &q, 10).unwrap();
    assert_eq!(
        all.len(),
        2,
        "two independent minimal justifications; got {}",
        all.len()
    );
    let (fixed, _) = owl_dl_reasoner::justify::logical_axioms(&o);
    for j in &all {
        assert_eq!(j.axioms.len(), 2, "each justification is 2 axioms");
        assert!(
            entails(
                &owl_dl_reasoner::justify::ontology_from(&fixed, &j.axioms),
                &q
            )
            .unwrap(),
            "each justification re-entails"
        );
    }
}

#[test]
fn find_all_respects_cap() {
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:A :D) SubClassOf(:D :C)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    assert_eq!(
        find_all_justifications(&o, &q, 1).unwrap().len(),
        1,
        "cap=1"
    );
}

#[test]
fn find_all_not_entailed_is_empty() {
    let o = onto("Declaration(Class(:A)) Declaration(Class(:B))");
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/B".into(),
    };
    assert!(find_all_justifications(&o, &q, 10).unwrap().is_empty());
}

#[test]
fn justification_renders_manchester() {
    use horned_owl::io::omn::AsManchester;
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("entailed");
    let rendered: Vec<String> = j
        .axioms
        .iter()
        .map(|c| c.as_manchester().to_string())
        .collect();
    // Readable Manchester, not Debug.
    assert!(
        rendered.iter().any(|s| s.contains("SubClassOf")),
        "got {rendered:?}"
    );
    assert!(
        !rendered.iter().any(|s| s.contains("SubClassOf { sub")),
        "must not be Debug output: {rendered:?}"
    );
}

/// On a real fixture, a known entailment's justification must be a subset of
/// the ontology that re-entails the query. Corpus-dependent → ignored.
#[test]
#[ignore = "needs the fetched corpus (ontologies/real/sio.ofn)"]
fn corpus_justification_invariants() {
    let path =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../ontologies/real/sio.ofn");
    if !path.exists() {
        eprintln!("SKIP: {} absent", path.display());
        return;
    }
    let file = std::fs::File::open(&path).unwrap();
    let (o, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut std::io::BufReader::new(file),
        ParserConfiguration::default(),
    )
    .unwrap();
    // Find a real entailed atomic subsumption via classify, then justify it.
    let c = owl_dl_reasoner::classify(&o).unwrap();
    let classes = c.classes().to_vec();
    let mut found_pair: Option<(String, String)> = None;
    'find: for s in &classes {
        for t in &classes {
            if s != t && c.is_subclass(s, t) {
                found_pair = Some((s.clone(), t.clone()));
                break 'find;
            }
        }
    }
    let Some((sub, sup)) = found_pair else {
        eprintln!("SKIP: no non-reflexive subsumption");
        return;
    };
    let q = Entailment::SubClassOf {
        sub: sub.clone(),
        sup: sup.clone(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("entailed pair must have a justification");
    let (fixed, candidates) = owl_dl_reasoner::justify::logical_axioms(&o);
    // (a) every justification axiom is a candidate axiom of the ontology
    for ax in &j.axioms {
        assert!(
            candidates.contains(ax),
            "justification axiom not in ontology"
        );
    }
    // (b) the justification re-entails the query
    assert!(
        entails(
            &owl_dl_reasoner::justify::ontology_from(&fixed, &j.axioms),
            &q
        )
        .unwrap(),
        "justification must re-entail the query"
    );
    eprintln!(
        "PASS: {sub} ⊑ {sup} — justification has {} axioms (minimal_guaranteed={})",
        j.axioms.len(),
        j.minimal_guaranteed
    );
}

// ---------------------------------------------------------------------------
// ⊥-locality module pre-pass: completeness + reduction canaries.
//
// A fixture with TWO distinct justifications for one entailment (A ⊑ C):
//   J1 = { A⊑B, B⊑C }                      (told chain)
//   J2 = { A⊑∃r.D, Domain(r,C) }           (existential + property domain)
// plus irrelevant axioms (unrelated chain, disjointness, an unrelated domain,
// and a ∀ axiom) that the ⊥-module must drop. This exercises the hand-written
// locality branches: SubClassOf, ∃ (ObjectSomeValuesFrom), domain, ⊔/¬ via the
// Class base case, DisjointClasses, and ∀ (ObjectAllValuesFrom) exclusion.
// ---------------------------------------------------------------------------

use horned_owl::model::Component;
use std::collections::{BTreeSet, HashSet};

const TWO_JUST_FIXTURE: &str = "\
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
Declaration(Class(:M)) Declaration(Class(:N)) Declaration(Class(:P)) Declaration(Class(:Q))\n\
Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:Z)) Declaration(Class(:W))\n\
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))\n\
SubClassOf(:A :B) SubClassOf(:B :C)\n\
SubClassOf(:A ObjectSomeValuesFrom(:r :D)) ObjectPropertyDomain(:r :C)\n\
SubClassOf(:X :Y) SubClassOf(:Y :Z) DisjointClasses(:P :Q)\n\
ObjectPropertyDomain(:s :W) SubClassOf(:M ObjectAllValuesFrom(:t :N))";

fn just_set(js: &[Justification<RcStr>]) -> HashSet<BTreeSet<Component<RcStr>>> {
    js.iter()
        .map(|j| j.axioms.iter().cloned().collect::<BTreeSet<_>>())
        .collect()
}

static JUSTIFY_ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct NoModuleGuard {
    prior: Option<std::ffi::OsString>,
}
impl NoModuleGuard {
    #[allow(unsafe_code)]
    fn on() -> Self {
        let prior = std::env::var_os("RUSTDL_JUSTIFY_NO_MODULE");
        // SAFETY: serialized via JUSTIFY_ENV_MUTEX; restored on Drop.
        unsafe { std::env::set_var("RUSTDL_JUSTIFY_NO_MODULE", "1") };
        Self { prior }
    }
}
impl Drop for NoModuleGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: see NoModuleGuard::on.
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var("RUSTDL_JUSTIFY_NO_MODULE", v),
                None => std::env::remove_var("RUSTDL_JUSTIFY_NO_MODULE"),
            }
        }
    }
}

struct DataGateGuard {
    prior: Option<std::ffi::OsString>,
}
impl DataGateGuard {
    #[allow(unsafe_code)]
    fn on() -> Self {
        let prior = std::env::var_os("RUSTDL_DATA_PROPERTIES");
        // SAFETY: serialized via JUSTIFY_ENV_MUTEX; restored on Drop.
        unsafe { std::env::set_var("RUSTDL_DATA_PROPERTIES", "1") };
        Self { prior }
    }
}
impl Drop for DataGateGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        unsafe {
            match &self.prior {
                Some(v) => std::env::set_var("RUSTDL_DATA_PROPERTIES", v),
                None => std::env::remove_var("RUSTDL_DATA_PROPERTIES"),
            }
        }
    }
}

#[test]
fn bot_module_drops_irrelevant_axioms() {
    let o = onto(TWO_JUST_FIXTURE);
    let (_fixed, candidates) = logical_axioms(&o);
    // 7 logical axioms total (2 + 2 relevant, 3 irrelevant: X⊑Y, Y⊑Z,
    // DisjointClasses, unrelated-domain, ∀ — actually 5 irrelevant).
    let mut seed = HashSet::new();
    seed.insert("http://t/A".to_string());
    seed.insert("http://t/C".to_string());
    let module = owl_dl_reasoner::justify::extract_bot_module(&candidates, &seed);
    assert_eq!(
        module.len(),
        4,
        "⊥-module for {{A,C}} must keep exactly the 4 relevant axioms, got {}",
        module.len()
    );
    for ax in &module {
        assert!(candidates.contains(ax), "module axiom must be a candidate");
    }
}

/// An axiom that names an individual gives a rule something to range over, so it stays beside
/// one; and what a rule names is in the signature.
#[test]
fn bot_module_beside_a_rule() {
    let module = |body: &str, seed: &str| {
        let o = onto(&format!(
            "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
             Ontology(<http://t/o>\n{body})"
        ));
        let (_fixed, candidates) = logical_axioms(&o);
        let seed = HashSet::from([format!("http://t/{seed}")]);
        owl_dl_reasoner::justify::extract_bot_module(&candidates, &seed).len()
    };
    let rule =
        |b: &str, h: &str| format!("DLSafeRule(Body({b}) Head(ClassAtom({h} Variable(<urn:x>))))");
    let names_b = "SubClassOf(:Z ObjectHasValue(:r :b))";
    assert_eq!(module(names_b, "C"), 0);
    assert_eq!(
        module(&format!("{names_b} {}", rule("", "owl:Nothing")), "C"),
        2
    );
    // `A(a)`, `A → B`, `B ⊑ C`: `B` comes in by the rule.
    let body = format!(
        "ClassAssertion(:A :a) SubClassOf(:B :C) {}",
        rule("ClassAtom(:A Variable(<urn:x>))", ":B")
    );
    assert_eq!(module(&body, "C"), 3);
}

#[test]
fn module_preserves_all_justifications() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let o = onto(TWO_JUST_FIXTURE);
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };

    // Module ON (default).
    let with_module = find_all_justifications(&o, &q, 16).unwrap();
    // Module OFF (full candidate set — ground-truth HST).
    let without_module = {
        let _g = NoModuleGuard::on();
        find_all_justifications(&o, &q, 16).unwrap()
    };

    let on = just_set(&with_module);
    let off = just_set(&without_module);
    assert_eq!(
        on, off,
        "⊥-module must not change the set of justifications (module-on vs module-off)"
    );
    assert_eq!(
        on.len(),
        2,
        "A ⊑ C has exactly two justifications, got {}",
        on.len()
    );
}

#[test]
fn component_entities_collects_classes_and_property() {
    // SubClassOf(:A, ∃:r.:D) — entities must be {A, r, D}.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:D)) Declaration(ObjectProperty(:r))\n\
         SubClassOf(:A ObjectSomeValuesFrom(:r :D))",
    );
    let (_fixed, candidates) = logical_axioms(&o);
    let sub_ax = candidates
        .iter()
        .find(|c| matches!(c, Component::SubClassOf(_)))
        .expect("the SubClassOf axiom");
    let ents = owl_dl_reasoner::justify::component_entities(sub_ax);
    assert!(ents.contains("http://t/A"), "missing A in {ents:?}");
    assert!(ents.contains("http://t/r"), "missing r in {ents:?}");
    assert!(ents.contains("http://t/D"), "missing D in {ents:?}");
}

#[test]
fn justify_subproperty() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q)) Declaration(ObjectProperty(:r))\n\
                  SubObjectPropertyOf(:p :q) SubObjectPropertyOf(:q :r)",
    );
    let q = Entailment::SubObjectProperty {
        sub: "http://t/p".into(),
        sup: "http://t/r".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("p⊑r entailed");
    assert_eq!(j.axioms.len(), 2, "got {:?}", j.axioms);
    let nq = Entailment::SubObjectProperty {
        sub: "http://t/r".into(),
        sup: "http://t/p".into(),
    };
    assert!(find_one_justification(&o, &nq).unwrap().is_none());
}

#[test]
fn justify_equivalent_object_properties() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
                  SubObjectPropertyOf(:p :q) SubObjectPropertyOf(:q :p)",
    );
    let q = Entailment::EquivalentObjectProperties {
        a: "http://t/p".into(),
        b: "http://t/q".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("p≡q entailed");
    assert!(!j.axioms.is_empty());
}

#[test]
fn justify_disjoint_object_properties() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
                  DisjointObjectProperties(:p :q)",
    );
    let q = Entailment::DisjointObjectProperties {
        a: "http://t/p".into(),
        b: "http://t/q".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("p,q disjoint told");
    assert_eq!(j.axioms.len(), 1);
}

#[test]
fn justify_object_property_assertion() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
                  Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
                  SubObjectPropertyOf(:p :q) ObjectPropertyAssertion(:p :a :b)",
    );
    let q = Entailment::ObjectPropertyAssertion {
        source: "http://t/a".into(),
        prop: "http://t/q".into(),
        target: "http://t/b".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("a q b entailed");
    assert_eq!(j.axioms.len(), 2);
    let nq = Entailment::ObjectPropertyAssertion {
        source: "http://t/b".into(),
        prop: "http://t/q".into(),
        target: "http://t/a".into(),
    };
    assert!(find_one_justification(&o, &nq).unwrap().is_none());
}

#[test]
fn justify_object_property_assertion_transitive() {
    // Issue #28: `anc(a,c)` is entailed purely by RBox transitivity over named
    // individuals. The old NegOPA-probe oracle returned `false` here; routing
    // through the RBox-complete `materialize` edge set closes the gap.
    let o = onto(
        "Declaration(ObjectProperty(:anc))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) Declaration(NamedIndividual(:c))\n\
         TransitiveObjectProperty(:anc) ObjectPropertyAssertion(:anc :a :b) ObjectPropertyAssertion(:anc :b :c)",
    );
    let q = Entailment::ObjectPropertyAssertion {
        source: "http://t/a".into(),
        prop: "http://t/anc".into(),
        target: "http://t/c".into(),
    };
    assert!(
        entails(&o, &q).unwrap(),
        "anc(a,c) entailed via transitivity"
    );
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("anc(a,c) entailed");
    // Justification is exactly the transitivity axiom + the two ground edges.
    assert_eq!(j.axioms.len(), 3, "got {:?}", j.axioms);
    // Negative control: the reverse edge anc(c,a) is not entailed.
    let nq = Entailment::ObjectPropertyAssertion {
        source: "http://t/c".into(),
        prop: "http://t/anc".into(),
        target: "http://t/a".into(),
    };
    assert!(find_one_justification(&o, &nq).unwrap().is_none());
}

#[test]
fn justify_object_property_assertion_symmetric() {
    // Issue #28: `sib(b,a)` entailed by RBox symmetry over named individuals.
    let o = onto(
        "Declaration(ObjectProperty(:sib))\n\
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
         SymmetricObjectProperty(:sib) ObjectPropertyAssertion(:sib :a :b)",
    );
    let q = Entailment::ObjectPropertyAssertion {
        source: "http://t/b".into(),
        prop: "http://t/sib".into(),
        target: "http://t/a".into(),
    };
    assert!(entails(&o, &q).unwrap(), "sib(b,a) entailed via symmetry");
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("sib(b,a) entailed");
    // Justification is exactly the symmetry axiom + the ground edge.
    assert_eq!(j.axioms.len(), 2, "got {:?}", j.axioms);
}

#[test]
fn justify_same_individual() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(NamedIndividual(:x)) \
                  Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
                  FunctionalObjectProperty(:p) ObjectPropertyAssertion(:p :x :a) ObjectPropertyAssertion(:p :x :b)",
    );
    let q = Entailment::SameIndividual {
        a: "http://t/a".into(),
        b: "http://t/b".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("a=b via functional");
    assert!(!j.axioms.is_empty());
}

#[test]
fn justify_different_individuals() {
    let o = onto(
        "Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n\
                  DifferentIndividuals(:a :b)",
    );
    let q = Entailment::DifferentIndividuals {
        a: "http://t/a".into(),
        b: "http://t/b".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("a≠b told");
    assert_eq!(j.axioms.len(), 1);
}

#[test]
fn justify_subdata_property() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    let o = onto(
        "Declaration(DataProperty(:dp)) Declaration(DataProperty(:dq)) Declaration(DataProperty(:dr))\n\
                  SubDataPropertyOf(:dp :dq) SubDataPropertyOf(:dq :dr)",
    );
    let q = Entailment::SubDataProperty {
        sub: "http://t/dp".into(),
        sup: "http://t/dr".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("dp⊑dr entailed");
    assert_eq!(j.axioms.len(), 2, "got {:?}", j.axioms);
    let nq = Entailment::SubDataProperty {
        sub: "http://t/dr".into(),
        sup: "http://t/dp".into(),
    };
    assert!(find_one_justification(&o, &nq).unwrap().is_none());
}

#[test]
fn justify_equivalent_data_properties() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    let o = onto(
        "Declaration(DataProperty(:dp)) Declaration(DataProperty(:dq))\n\
                  SubDataPropertyOf(:dp :dq) SubDataPropertyOf(:dq :dp)",
    );
    let q = Entailment::EquivalentDataProperties {
        a: "http://t/dp".into(),
        b: "http://t/dq".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("dp≡dq entailed");
    assert!(!j.axioms.is_empty());
}

#[test]
fn justify_data_property_value_entailed() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    // dp⊑dq, dp(a,5) ⇒ dq(a,5) entailed.
    let src = "Prefix(:=<http://t/>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://t/o>\n\
               Declaration(DataProperty(:dp)) Declaration(DataProperty(:dq))\n\
               Declaration(NamedIndividual(:a))\n\
               SubDataPropertyOf(:dp :dq)\n\
               DataPropertyAssertion(:dp :a \"5\"^^xsd:integer)\n\
               )";
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    let q = Entailment::DataPropertyValue {
        source: "http://t/a".into(),
        prop: "http://t/dq".into(),
        value_lexical: "5".into(),
        value_datatype: "http://www.w3.org/2001/XMLSchema#integer".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("dq(a,5) entailed");
    assert!(!j.axioms.is_empty(), "got {:?}", j.axioms);
}

#[test]
fn justify_data_property_value_not_entailed() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    let src = "Prefix(:=<http://t/>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://t/o>\n\
               Declaration(DataProperty(:dp)) Declaration(NamedIndividual(:a))\n\
               DataPropertyAssertion(:dp :a \"5\"^^xsd:integer)\n\
               )";
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    // dp(a,6) is NOT entailed.
    let q = Entailment::DataPropertyValue {
        source: "http://t/a".into(),
        prop: "http://t/dp".into(),
        value_lexical: "6".into(),
        value_datatype: "http://www.w3.org/2001/XMLSchema#integer".into(),
    };
    assert!(
        find_one_justification(&o, &q).unwrap().is_none(),
        "dp(a,6) must NOT be entailed (no FP)"
    );
}

#[test]
fn justify_probe_symbols_never_in_output() {
    let o = onto(
        "Declaration(ObjectProperty(:p)) Declaration(ObjectProperty(:q))\n\
                  SubObjectPropertyOf(:p :q)",
    );
    let q = Entailment::SubObjectProperty {
        sub: "http://t/p".into(),
        sup: "http://t/q".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("entailed");
    for ax in &j.axioms {
        assert!(
            !format!("{ax:?}").contains("rustdl-justify-probe"),
            "probe leaked"
        );
    }
}

#[test]
fn justify_disjoint_data_properties_entailed() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    // DisjointDataProperties(:p :q) is directly asserted ⇒ the justification
    // set must contain that axiom.
    let src = "Prefix(:=<http://t/>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://t/o>\n\
               Declaration(DataProperty(:p)) Declaration(DataProperty(:q))\n\
               DisjointDataProperties(:p :q)\n\
               )";
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    let q = Entailment::DisjointDataProperties {
        a: "http://t/p".into(),
        b: "http://t/q".into(),
    };
    let j = find_one_justification(&o, &q)
        .unwrap()
        .expect("p,q disjoint told");
    assert_eq!(j.axioms.len(), 1, "got {:?}", j.axioms);
}

#[test]
fn justify_disjoint_data_properties_not_entailed() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    // No DisjointDataProperties axiom ⇒ the query is NOT entailed.
    let src = "Prefix(:=<http://t/>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://t/o>\n\
               Declaration(DataProperty(:p)) Declaration(DataProperty(:q))\n\
               )";
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    let q = Entailment::DisjointDataProperties {
        a: "http://t/p".into(),
        b: "http://t/q".into(),
    };
    assert!(
        find_one_justification(&o, &q).unwrap().is_none(),
        "p,q NOT disjoint (no FP)"
    );
}

#[test]
fn justify_disjoint_data_properties_range_excludes_probe_not_entailed() {
    let _lock = JUSTIFY_ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _g = DataGateGuard::on();
    // DataPropertyRange(:p, xsd:string) is asserted.  The reduction probe uses
    // 0^^xsd:integer; asserting p(probe,0^^integer) alone violates the string
    // range → inconsistent on its own → the c1 guard fires → NOT entailed,
    // even though there is no DisjointDataProperties axiom.
    // Without the c1 guard this would incorrectly return Some(...).
    let src = "Prefix(:=<http://t/>) \
               Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
               Ontology(<http://t/o>\n\
               Declaration(DataProperty(:p)) Declaration(DataProperty(:q))\n\
               DataPropertyRange(:p xsd:string)\n\
               )";
    let (o, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse");
    let q = Entailment::DisjointDataProperties {
        a: "http://t/p".into(),
        b: "http://t/q".into(),
    };
    assert!(
        find_one_justification(&o, &q).unwrap().is_none(),
        "range clash on probe must not be mistaken for disjointness entailment"
    );
}

#[test]
fn prepared_justifier_matches_the_one_shot_functions() {
    // The prepared and one-shot paths share the search but attach the fragment
    // separately (the one-shot path classifies lazily, only when entailed), so
    // pin that they agree — axioms, fragment, and the not-entailed verdict.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:A :D) SubClassOf(:D :C)",
    );
    let entailed = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    let not_entailed = Entailment::SubClassOf {
        sub: "http://t/C".into(),
        sup: "http://t/A".into(),
    };
    let prepared = PreparedJustifier::prepare(&o);

    let one = prepared.find_one(&entailed).unwrap().expect("entailed");
    let cold = find_one_justification(&o, &entailed)
        .unwrap()
        .expect("entailed");
    assert_eq!(one.axioms, cold.axioms, "same justification");
    assert_eq!(one.fragment, cold.fragment, "same fragment");
    assert_eq!(one.minimal_guaranteed, cold.minimal_guaranteed);

    let all_prepared = prepared.find_all(&entailed, 10).unwrap();
    let all_cold = find_all_justifications(&o, &entailed, 10).unwrap();
    assert_eq!(
        all_prepared.len(),
        all_cold.len(),
        "same justification count"
    );
    for (p, c) in all_prepared.iter().zip(&all_cold) {
        assert_eq!(p.axioms, c.axioms);
        assert_eq!(p.fragment, c.fragment);
    }

    assert!(prepared.find_one(&not_entailed).unwrap().is_none());
    assert!(find_one_justification(&o, &not_entailed).unwrap().is_none());
    assert!(prepared.find_all(&not_entailed, 10).unwrap().is_empty());
    assert!(
        find_all_justifications(&o, &not_entailed, 10)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn justification_axioms_come_back_in_canonical_order() {
    // `SetOntology` iterates a `HashSet` whose hasher is seeded per PROCESS, and
    // QuickXplain/HST follow their input order — so without the canonical sort
    // in `localized_candidates` the same query reports its axioms in a different
    // order on every run (and can pick a different justification when several
    // exist). Pin the sort here: `report`/`justify --json` diffability rests on it.
    let o = onto(
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
                  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:A :D) SubClassOf(:D :C)",
    );
    let q = Entailment::SubClassOf {
        sub: "http://t/A".into(),
        sup: "http://t/C".into(),
    };
    let j = find_one_justification(&o, &q).unwrap().expect("entailed");
    assert_eq!(j.axioms.len(), 2);
    assert!(
        j.axioms.is_sorted(),
        "find-one justification must be in canonical order: {:?}",
        j.axioms
    );
    for j in find_all_justifications(&o, &q, 10).unwrap() {
        assert!(
            j.axioms.is_sorted(),
            "find-all justification must be in canonical order: {:?}",
            j.axioms
        );
    }
}
