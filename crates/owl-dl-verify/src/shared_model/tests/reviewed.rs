//! The cases of the independent review of the prototype (2026-12-27), by its file names,
//! with `HermiT`'s verdict. The prototype certified the wrong thing in each.

use crate::shared_model::Report;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::time::{Duration, Instant};

use super::{
    Attempt, BuildError, Candidate, CheckFailure, Checker, Edge, GaveUp, Inclusion, Limits,
    Nothing, Refusal, RoleAutomata, Work, candidates, convert_ontology, parse, parse_document,
    report, run, saturate,
};
use crate::shared_model::{run_on, unaccounted};

/// `n` disjoint roles, listed from `first` on.
fn disjoint(n: usize, first: usize) -> String {
    let mut out = String::from("DisjointObjectProperties(");
    for i in 0..n {
        let _ = write!(out, " :r{}", (first + i) % n);
    }
    out + ")\n"
}

/// `HermiT`: `A ⊑ D` (`wideD.ofn`), `A ⊑ ⊥` (`wide.ofn`). A 32-bit mask took the operands 0
/// and 32 for one.
#[test]
fn wide_disjoint_roles_are_all_told_apart() {
    for n in [2, 31, 32, 33, 64, 65] {
        for first in [0, 1, n / 2] {
            for (i, j) in [(0, n - 1), (0, n / 2), (n / 2, n - 1)] {
                if i == j {
                    continue;
                }
                let both =
                    format!("ObjectIntersectionOf(ObjectHasSelf(:r{i}) ObjectHasSelf(:r{j}))");
                let roles = disjoint(n, first);
                let r = report(&format!("{roles} SubClassOf(:A ObjectUnionOf({both} :D))"));
                // Open, or certified with the superclass.
                assert!(r.supers("A").is_none_or(|v| v.contains("D")), "{n} {i} {j}");
                assert!(r.certifies("D"));
                let r = report(&format!(
                    "{roles} SubClassOf(:A {both}) Declaration(Class(:D))"
                ));
                assert!(!r.certifies("A") && r.certifies("D"), "{n} {i} {j}");
                // One role below both, and a proof by an inverse.
                let r = report(&format!(
                    "{roles} SubObjectPropertyOf(:p :r{i}) SubObjectPropertyOf(:p :r{j})
                     SubClassOf(:A ObjectSomeValuesFrom(:p :D))"
                ));
                assert!(!r.certifies("A") && r.certifies("D"), "{n} {i} {j}");
                let r = report(&format!(
                    "{roles} SubObjectPropertyOf(:p :r{i})
                     SubObjectPropertyOf(ObjectInverseOf(:q) :r{j}) InverseObjectProperties(:p :q)
                     SubClassOf(:A ObjectSomeValuesFrom(:p :D))"
                ));
                assert!(!r.certifies("A") && r.certifies("D"), "{n} {i} {j}");
                // Two proofs of one operand are no overlap.
                let r = report(&format!(
                    "{roles} SubObjectPropertyOf(:p :r{i}) SubObjectPropertyOf(:q :r{i})
                     SubClassOf(:A ObjectIntersectionOf(ObjectHasSelf(:p) ObjectHasSelf(:q)))"
                ));
                assert!(r.certifies("A"), "{n} {i} {j}");
            }
        }
    }
}

/// Equivalent roles are one letter but two operands: disjoint, they are empty.
#[test]
fn disjoint_equivalent_roles_are_empty() {
    let r = report(
        "DisjointObjectProperties(:p :q) EquivalentObjectProperties(:p :q)
         SubClassOf(:A ObjectSomeValuesFrom(:p :B))",
    );
    assert!(!r.certifies("A") && r.certifies("B"));
}

/// `HermiT`: `A ⊑ ⊥` (`space.ofn`), `A ⊑ D` (`missing.ofn`). Valid white space.
#[test]
fn white_space_before_a_parenthesis_changes_nothing() {
    let r = report("Declaration(Class(:G)) SubClassOf(:A ObjectComplementOf (:A))");
    assert!(!r.certifies("A") && r.certifies("G"));
    let r = report("SubClassOf(:A ObjectIntersectionOf (:A :D))");
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A", "D"])));
    assert_eq!(r.classes.len(), 2, "no class named after a keyword");
}

/// `HermiT`: `A ⊑ ⊥` in all three (`implicit.ofn`, `top.ofn`, `builtrole.ofn`): the prefix
/// `owl:` needs no declaration.
#[test]
fn an_undeclared_owl_prefix_still_means_owl() {
    let document = |axiom: &str| {
        parse_document(&format!(
            "Prefix(:=<urn:t#>)\nOntology(<urn:t>\nDeclaration(Class(:A))\n\
             Declaration(Class(:G))\n{axiom}\n)"
        ))
    };
    for axiom in [
        "SubClassOf(:A owl:Nothing)",
        "SubClassOf(owl:Thing ObjectComplementOf(:A))",
    ] {
        let r = run(&document(axiom), &Limits::default()).unwrap();
        assert_eq!(r.classes, ["urn:t#A", "urn:t#G"], "no class owl:Nothing");
        assert!(!r.certifies("A") && r.certifies("G"), "{axiom}");
    }
    let onto = document("SubClassOf(:A ObjectSomeValuesFrom(owl:bottomObjectProperty :A))");
    assert_eq!(Checker::new(&onto).unwrap_err(), Refusal::BottomRole);
}

/// `HermiT`: `A ⊑ urn:myowl#Thing` (`alias.ofn`), an ordinary class.
#[test]
fn a_name_that_ends_like_a_built_in_is_ordinary() {
    let r = report("Declaration(Class(<urn:myowl#Thing>)) SubClassOf(:A <urn:myowl#Thing>)");
    assert_eq!(
        r.supers("A"),
        Some(BTreeSet::from(["A", "urn:myowl#Thing"]))
    );
    // `badrole.ofn`, `HermiT`: `A ⊑ ⊥`.
    let r = report(
        "IrreflexiveObjectProperty(<urn:myowl#topObjectProperty>) Declaration(Class(:G))
         SubClassOf(:A ObjectSomeValuesFrom(<urn:myowl#topObjectProperty> :A))
         SubClassOf(:A ObjectAllValuesFrom(<urn:myowl#topObjectProperty> ObjectComplementOf(:A)))",
    );
    assert!(!r.certifies("A") && r.certifies("G"));
}

/// `HermiT`: `A ⊑ ⊥` in `skip.ofn` and `role.ofn`. Nothing is skipped: the first is
/// evaluated, the second refused.
#[test]
fn no_axiom_is_skipped() {
    let r = report(
        "ReflexiveObjectProperty(:r) SubClassOf(:A ObjectComplementOf(ObjectHasSelf(:r)))
         Declaration(Class(:G))",
    );
    assert!(!r.certifies("A") && r.certifies("G"));
    let onto = parse("SubClassOf(:A ObjectSomeValuesFrom(owl:bottomObjectProperty :A))");
    assert_eq!(Checker::new(&onto).unwrap_err(), Refusal::BottomRole);
}

/// `HermiT`: `A` is satisfiable in `dup.ofn`, `A ⊑ U` in the union: operands are a set.
#[test]
fn repeated_operands_count_once() {
    let r = report("DisjointClasses(:A :A :B)");
    assert!(r.certifies("A") && r.certifies("B") && r.clashing.is_empty());
    let r = report("DisjointUnion(:U :A :A :B)");
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A", "U"])));
    let r = report("DisjointObjectProperties(:p :p :q) SubClassOf(:A ObjectHasSelf(:p))");
    assert!(r.certifies("A"));
    // Different expressions stay different operands, whatever they denote.
    let r = report("DisjointClasses(:A ObjectIntersectionOf(:A owl:Thing)) Declaration(Class(:G))");
    assert!(!r.certifies("A") && r.certifies("G"));
}

/// `irr.ofn`: outside OWL 2 DL; `A` is empty in every interpretation.
#[test]
fn a_recursive_chain_is_refused() {
    let onto = parse(
        "SubObjectPropertyOf(ObjectPropertyChain(:p :r :q) :r) SubClassOf(:A ObjectHasSelf(:p))
         SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:q :A)))
         SubClassOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:A)))",
    );
    let got = run(&onto, &Limits::default()).unwrap_err();
    assert_eq!(got, Nothing::Refused(Refusal::IrregularRoles));
}

/// `empty.ofn`, inconsistent: no element, no claim. Neither from an empty candidate.
#[test]
fn an_empty_domain_certifies_nothing() {
    let onto = parse("Declaration(Class(:A)) SubClassOf(owl:Thing owl:Nothing)");
    match run(&onto, &Limits::default()) {
        Ok(r) => assert_eq!(r.certificate.certified(), 0),
        Err(e) => assert_eq!(e, Nothing::Inconsistent),
    }
    let checker = Checker::new(&onto).unwrap();
    let mut one = Candidate::default();
    for _ in 0..2 {
        let c = checker.certify(&one, u64::MAX, 9).unwrap();
        assert_eq!((c.certified(), c.elements), (0, 0));
        one.labels.push(Vec::new());
    }
}

/// `count.ofn` and `max.ofn` made the prototype panic.
#[test]
fn unsupported_counting_does_not_panic() {
    let onto = parse("TransitiveObjectProperty(:r) FunctionalObjectProperty(:r)");
    assert!(matches!(
        Checker::new(&onto),
        Err(Refusal::CompositeRole(_))
    ));
    let r = report("SubClassOf(:A ObjectMaxCardinality(2 :r ObjectComplementOf(:A)))");
    assert!(r.certifies("A"));
}

// ---- removal and rechecking ----

fn graph(classes: &[&str], labels: &[&[u32]], edges: &[(u32, u32, u32)]) -> Candidate {
    Candidate {
        classes: classes.iter().map(|c| format!("urn:t#{c}")).collect(),
        roles: ["r", "p"].map(|r| format!("urn:t#{r}")).to_vec(),
        labels: labels.iter().map(|l| l.to_vec()).collect(),
        edges: edges
            .iter()
            .map(|&(from, role, to)| Edge {
                from,
                role,
                inverse: false,
                to,
            })
            .collect(),
        individuals: Vec::new(),
    }
}

/// Element 1 goes for its loop; element 0 loses its only predecessor with it.
#[test]
fn a_lost_predecessor_is_noticed_in_the_next_round() {
    let onto = parse(
        "IrreflexiveObjectProperty(:p) Declaration(Class(:S))
         SubClassOf(:B ObjectSomeValuesFrom(ObjectInverseOf(:r) owl:Thing))",
    );
    let checker = Checker::new(&onto).unwrap();
    let c = graph(
        &["B", "S"],
        &[&[0], &[], &[], &[1]],
        &[(1, 1, 1), (1, 0, 0)],
    );
    let certificate = checker.certify(&c, u64::MAX, 9).unwrap();
    assert_eq!(
        (
            certificate.rounds,
            certificate.elements,
            certificate.certified()
        ),
        (3, 2, 1)
    );
    // The bound falls after the first removal: nothing is published.
    for rounds in 0..3 {
        let failure = checker.certify(&c, u64::MAX, rounds).unwrap_err();
        assert_eq!(failure, CheckFailure::RoundBound);
    }
    // With a second predecessor, two are needed: element 2 reaches 0 and goes as well.
    let onto = parse(
        "IrreflexiveObjectProperty(:p) Declaration(Class(:S))
         SubClassOf(:B ObjectMinCardinality(2 ObjectInverseOf(:r) owl:Thing))",
    );
    let checker = Checker::new(&onto).unwrap();
    let edges = [(1, 1, 1), (1, 0, 0), (2, 0, 0)];
    let c = graph(&["B", "S"], &[&[0], &[], &[], &[1]], &edges);
    let certificate = checker.certify(&c, u64::MAX, 9).unwrap();
    assert_eq!(
        (
            certificate.rounds,
            certificate.elements,
            certificate.certified()
        ),
        (3, 1, 1)
    );
}

/// 0 → 1 → 2 by a transitive role; 1 also needs 3, which fails: 0 and 1 go. Element 4 has
/// another witness and stays.
#[test]
fn a_broken_path_removes_what_needs_it() {
    let onto = parse(
        "TransitiveObjectProperty(:r) IrreflexiveObjectProperty(:p)
         SubClassOf(:A ObjectSomeValuesFrom(:r :B))",
    );
    let checker = Checker::new(&onto).unwrap();
    let edges = [(0, 0, 1), (1, 0, 2), (1, 0, 3), (3, 1, 3), (4, 0, 2)];
    let c = graph(&["A", "B"], &[&[0], &[], &[1], &[], &[0]], &edges);
    let certificate = checker.certify(&c, u64::MAX, 9).unwrap();
    assert_eq!((certificate.elements, certificate.certified()), (2, 2));
}

/// Removing 1 makes `∀r⁻.⊥` true at 0, which then violates the axiom.
#[test]
fn a_universal_that_becomes_true_is_noticed() {
    let onto = parse(
        "IrreflexiveObjectProperty(:p) Declaration(Class(:S))
         SubClassOf(ObjectIntersectionOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) owl:Nothing)) :C)",
    );
    let checker = Checker::new(&onto).unwrap();
    let c = graph(&["B", "S"], &[&[0], &[], &[1]], &[(1, 1, 1), (1, 0, 0)]);
    let certificate = checker.certify(&c, u64::MAX, 9).unwrap();
    assert_eq!(
        (
            certificate.rounds,
            certificate.elements,
            certificate.certified()
        ),
        (3, 1, 1)
    );
}

/// An element that satisfies a definition without its label is a violation.
#[test]
fn a_missing_label_violates_the_equivalence() {
    let onto = parse("EquivalentClasses(:A ObjectSomeValuesFrom(:r :B))");
    let checker = Checker::new(&onto).unwrap();
    let c = graph(
        &["A", "B"],
        &[&[], &[1], &[0], &[1]],
        &[(0, 0, 1), (2, 0, 3)],
    );
    let certificate = checker.certify(&c, u64::MAX, 9).unwrap();
    assert_eq!((certificate.removed, certificate.certified()), (1, 2));
}

/// Two certificates: a class in one of them only is certified, not treated as having an
/// empty label; a class in both keeps the common superclasses.
#[test]
fn certificates_merge_per_class() {
    let onto = parse("SubClassOf(:A ObjectUnionOf(:B :C)) SubClassOf(:D :B)");
    let checker = Checker::new(&onto).unwrap();
    let names = ["A", "B", "C", "D"];
    let certify = |labels: &[&[u32]]| {
        let c = graph(&names, labels, &[]);
        checker.certify(&c, u64::MAX, 9).unwrap()
    };
    let mut both = certify(&[&[0, 1]]);
    both.merge(certify(&[&[0, 2], &[3, 1]]));
    let supers = |c: &str| {
        let v = both.supers(checker.class(&format!("urn:t#{c}")).unwrap());
        v.map(|v| {
            v.iter()
                .map(|&d| checker.classes()[d as usize].as_str())
                .collect::<BTreeSet<_>>()
        })
    };
    assert_eq!(supers("A"), Some(BTreeSet::from(["urn:t#A"])));
    assert_eq!(supers("D"), Some(BTreeSet::from(["urn:t#B", "urn:t#D"])));
    assert_eq!(supers("C"), Some(BTreeSet::from(["urn:t#A", "urn:t#C"])));
}

// ---- the code review of 2026-12-27 ----

fn candidate(labels: &[&[u32]], individual: u32) -> Candidate {
    Candidate {
        classes: vec!["urn:t#A".into()],
        labels: labels.iter().map(|l| l.to_vec()).collect(),
        individuals: vec![("urn:t#a".into(), individual)],
        ..Candidate::default()
    }
}

/// An individual outside the domain is in every complement: the ontology is inconsistent.
#[test]
fn an_individual_outside_the_domain_is_no_model() {
    let onto = parse(
        "SubClassOf(owl:Thing :A) ClassAssertion(ObjectComplementOf(:A) :a)
         ObjectPropertyAssertion(:r :a :a)",
    );
    let checker = Checker::new(&onto).unwrap();
    let edge = |from, role, to| Edge {
        from,
        role,
        inverse: false,
        to,
    };
    let with = |e: Edge| Candidate {
        roles: vec!["urn:t#r".into()],
        edges: vec![e],
        ..candidate(&[&[0]], 0)
    };
    for (malformed, what) in [
        (candidate(&[&[0]], 1), "an individual outside the domain"),
        (candidate(&[], 0), "an individual outside the domain"),
        (candidate(&[&[1]], 0), "a label outside the class list"),
        (with(edge(0, 1, 0)), "an edge outside the role list"),
        (with(edge(1, 0, 0)), "an edge outside the domain"),
        (with(edge(0, 0, 1)), "an edge outside the domain"),
    ] {
        let failure = checker.certify(&malformed, u64::MAX, usize::MAX);
        let want = CheckFailure::Malformed(what);
        assert_eq!(failure.unwrap_err(), want, "{malformed:?}");
    }
    let failure = checker.certify(&candidate(&[&[0]], 0), u64::MAX, usize::MAX);
    assert_eq!(failure.unwrap_err(), CheckFailure::IndividualRemoved);
}

/// Conversion shares the filler of an exact cardinality between its two bounds: written out,
/// 30 levels are 2^30 leaves.
#[test]
fn nested_exact_cardinalities_are_not_written_out() {
    let nested = |depth: usize| {
        let filler = (0..depth).fold(":B".to_owned(), |x, _| {
            format!("ObjectExactCardinality(2 :r {x})")
        });
        parse(&format!("SubClassOf(:A {filler})"))
    };
    assert!(run(&nested(3), &Limits::default()).is_ok());
    for depth in [30, 60] {
        let stopped = run(&nested(depth), &Limits::default()).unwrap_err();
        assert!(stopped.to_string().contains("too many rules"), "{stopped}");
    }
}

/// The superclass lists are paid for before they are made, and bounded together.
#[test]
fn the_certificate_is_charged() {
    let n = 50_000u32;
    let classes: String = (0..n).fold(String::new(), |mut out, c| {
        let _ = writeln!(out, "Declaration(Class(:C{c}))");
        out
    });
    let checker = Checker::new(&parse(&classes)).unwrap();
    let all = Candidate {
        classes: (0..n).map(|c| format!("urn:t#C{c}")).collect(),
        labels: vec![(0..n).collect()],
        ..Candidate::default()
    };
    let certify = |work| checker.certify(&all, work, 1).unwrap_err();
    assert_eq!(certify(0), CheckFailure::WorkBound);
    assert_eq!(certify(u64::MAX), CheckFailure::TooLarge);
}

/// A deep role hierarchy needs no deep stack: a refusal or an answer, no overflow.
#[test]
fn deep_role_hierarchies_do_not_overflow_the_stack() {
    // Low letters on top, so that the first one asks for all others.
    let chain = |n: u32| -> Vec<Inclusion> { (1..n).map(|i| (vec![2 * i], 2 * (i - 1))).collect() };
    let small = std::thread::Builder::new().stack_size(128 << 10);
    let built = small.spawn(move || {
        let deep = RoleAutomata::build(50_000, &chain(50_000));
        assert_eq!(deep.unwrap_err(), BuildError::TooLarge);
        RoleAutomata::build(1_500, &chain(1_500)).err()
    });
    let built = built.unwrap().join().expect("no overflow");
    assert!(matches!(built, None | Some(BuildError::TooLarge)));
}

// ---- rules ----

const CHAIN_RULE: &str = "DLSafeRule(
    Body(ObjectPropertyAtom(:part Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#y>))
         ObjectPropertyAtom(:near Variable(<urn:swrl:var#y>) Variable(<urn:swrl:var#z>)))
    Head(ObjectPropertyAtom(:near Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#z>))))\n";

fn nothing(body: &str) -> Nothing {
    run(&parse(body), &Limits::default()).unwrap_err()
}

#[test]
fn a_rule_binds_named_individuals_only() {
    // Elements of classes, and the anonymous individual, break the rule; named ones do not.
    let anonymous = format!(
        "{CHAIN_RULE}SubClassOf(:A ObjectSomeValuesFrom(:part ObjectSomeValuesFrom(:near :B)))
         ClassAssertion(:A :i) ObjectPropertyAssertion(:part _:x :i)
         ObjectPropertyAssertion(:near :i :j)"
    );
    let r = report(&anonymous);
    assert!(r.certifies("A") && r.certifies("B"));
    // A named one does. The construction does not apply rules, so nothing repairs it.
    let named = anonymous.replace("_:x", ":x");
    assert!(matches!(nothing(&named), Nothing::NoModel(_)));
    // With the head asserted the rule holds again.
    let r = report(&(named + "\nObjectPropertyAssertion(:near :x :j)"));
    assert!(r.certifies("A"));
}

#[test]
fn a_rule_ranges_over_individuals_that_are_only_declared() {
    let rule = "DLSafeRule(Body(ClassAtom(owl:Thing Variable(<urn:swrl:var#x>))) Head())";
    // No individual, no assignment.
    assert!(report(&format!("SubClassOf(:A :B) {rule}")).certifies("A"));
    let declared = format!("Declaration(NamedIndividual(:i)) SubClassOf(:A :B) {rule}");
    assert!(matches!(nothing(&declared), Nothing::NoModel(_)));
}

/// Conversion drops rules. That is excused exactly as far as the checker tests them.
#[test]
fn only_a_tested_rule_excuses_a_dropped_axiom() {
    let onto = parse(&format!("{CHAIN_RULE}SubClassOf(:A :B)"));
    let checker = Checker::new(&onto).unwrap();
    let mut internal = convert_ontology(&onto).unwrap();
    assert_eq!(internal.dropped.total(), 0, "the rule is applied");
    internal.dropped.record("Rule: one reason".into());
    assert_eq!(unaccounted(&checker, &internal), []);
    // A rule the checker has not seen.
    let none = Checker::new(&parse("SubClassOf(:A :B)")).unwrap();
    let rule = ("Rule: one reason".to_owned(), 1);
    assert_eq!(unaccounted(&none, &internal), [rule]);
    // A converter that applies the rule leaves nothing to excuse.
    let applied = convert_ontology(&parse("SubClassOf(:A :B)")).unwrap();
    assert_eq!(unaccounted(&checker, &applied), []);
    // More dropped rules than tested ones.
    let mut two = internal.dropped.clone();
    two.record("Rule: another reason".into());
    let one = std::mem::replace(&mut internal.dropped, two);
    assert_eq!(unaccounted(&checker, &internal).len(), 2);
    internal.dropped = one;
    // Something else besides the rule.
    internal.dropped.record("AnotherKind".into());
    let closure = saturate(&internal);
    let stopped = run_on(checker, &internal, &closure, &Limits::default()).unwrap_err();
    assert_eq!(stopped, Nothing::Dropped(vec![("AnotherKind".into(), 1)]));
}

#[test]
fn a_deadline_stops_the_run_with_a_reason() {
    let limits = Limits {
        deadline: Some(Instant::now()),
        ..Limits::default()
    };
    // A small ontology gets to the checker, a larger one does not.
    let onto = parse("SubClassOf(:A ObjectSomeValuesFrom(:r :B))");
    let Err(Nothing::NoModel(attempts)) = run(&onto, &limits) else {
        panic!("the deadline has passed");
    };
    assert!(!attempts.is_empty());
    let checked = |a: &Attempt| *a == Attempt::Failed(CheckFailure::Deadline);
    assert!(attempts.iter().all(checked), "{attempts:?}");
    let chain = (0..2_000).map(|i| format!("SubClassOf(:A{i} :A{})", i + 1));
    let large = chain.collect::<Vec<_>>().join("\n");
    let stopped = Nothing::NoModel(vec![Attempt::GaveUp(GaveUp::Deadline)]);
    assert_eq!(run(&parse(&large), &limits).unwrap_err(), stopped);
    let mut checker = Checker::new(&onto).unwrap();
    checker.set_deadline(limits.deadline);
    let stopped = checker.certify(&candidate(&[&[0]], 0), u64::MAX, 1);
    assert_eq!(stopped.unwrap_err(), CheckFailure::Deadline);
}

/// Many chains into one role: the subsets of the determinisation have many targets with
/// long closures each. The builder stops instead of taking cubic time.
#[test]
fn chains_into_one_role_are_bounded() {
    let fan = |n: u32| -> Vec<Inclusion> { (1..=n).map(|k| (vec![0, 2 * k], 0)).collect() };
    assert!(RoleAutomata::build(51, &fan(50)).is_ok());
    let start = Instant::now();
    let refused = RoleAutomata::build(2_001, &fan(2_000)).unwrap_err();
    assert_eq!(refused, BuildError::TooLarge);
    // Unbounded, this takes tens of minutes.
    assert!(start.elapsed().as_secs() < 60);
    // So does the verification.
    let m = RoleAutomata::build(51, &fan(50)).unwrap();
    assert_eq!(m.contains(&[0], 0, &mut Work(3)), Err(BuildError::TooLarge));
    assert_eq!(m.mirrored(0, &mut Work(3)), Err(BuildError::TooLarge));
}

/// What the RDF/XML reader leaves out is an axiom the checker has not seen.
#[test]
fn parser_gaps_are_refused_by_the_checker_itself() {
    let read = |filler: &str| {
        let owl = "http://www.w3.org/2002/07/owl#";
        let text = format!(
            r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
                xmlns:owl="{owl}" xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#">
            <owl:Ontology rdf:about="urn:t"/><owl:ObjectProperty rdf:about="urn:t#r"/>
            <owl:Class rdf:about="urn:t#B"/>
            <owl:Class rdf:about="urn:t#A"><rdfs:subClassOf><owl:Restriction>
            <owl:onProperty rdf:resource="urn:t#r"/>{filler}
            </owl:Restriction></rdfs:subClassOf></owl:Class></rdf:RDF>"#
        );
        Checker::new(&owl_dl_core::rdf::read_rdf_xml(text.as_bytes()).unwrap())
    };
    let some = r#"<owl:someValuesFrom rdf:resource="urn:t#B"/>"#;
    assert_eq!(read(some).unwrap().axioms(), 1);
    let gap = read(r#"<owl:unknownValuesFrom rdf:resource="urn:t#B"/>"#).unwrap_err();
    assert!(matches!(gap, Refusal::ParserGap(_)), "{gap:?}");
}

/// The second review planted a checker that reads the chain `r ∘ s` as `r ∘ r ∘ s`. The
/// construction proposes models, so its candidates did not show it; these do: `:A` reaches
/// `:C` over the chain alone, and is not in `:B`.
#[test]
fn a_chain_is_read_as_written() {
    for chain in [
        "ObjectPropertyChain(:r :s) :s",
        "ObjectPropertyChain(:s :r) :s",
        "ObjectPropertyChain(:r :s) :t",
        "ObjectPropertyChain(ObjectInverseOf(:s) ObjectInverseOf(:r)) ObjectInverseOf(:s)",
        "ObjectPropertyChain(ObjectInverseOf(:s) ObjectInverseOf(:r)) ObjectInverseOf(:t)",
    ] {
        let left = chain.starts_with("ObjectPropertyChain(:s");
        let sup = if chain.contains(":t") { ":t" } else { ":s" };
        let onto = parse(&format!(
            "Declaration(Class(:A)) SubObjectPropertyOf({chain})
             SubClassOf(ObjectSomeValuesFrom({sup} :C) :B)"
        ));
        let checker = Checker::new(&onto).unwrap();
        let edge = |from, role, to| Edge {
            from,
            role,
            inverse: false,
            to,
        };
        let (first, second) = if left { (1, 0) } else { (0, 1) };
        let candidate = |label: Vec<u32>| Candidate {
            classes: ["A", "B", "C"].map(|c| format!("urn:t#{c}")).to_vec(),
            roles: ["r", "s"].map(|r| format!("urn:t#{r}")).to_vec(),
            // The middle element satisfies the axiom, whatever it needs.
            labels: vec![label, vec![1], vec![2]],
            edges: vec![edge(0, first, 1), edge(1, second, 2)],
            individuals: Vec::new(),
        };
        let a = checker.class("urn:t#A").unwrap();
        let b = checker.class("urn:t#B").unwrap();
        let certify = |label| checker.certify(&candidate(label), u64::MAX, 9).unwrap();
        assert!(certify(vec![0, 1]).supers(a).unwrap().contains(&b));
        assert_eq!(certify(vec![0]).supers(a), None, "{chain}");
    }
}

/// The construction numbers roles its own way, and may know roles the checker does not.
#[test]
fn automata_follow_the_order_of_the_roles() {
    let onto = parse(
        "SubObjectPropertyOf(:r :s) SubObjectPropertyOf(ObjectPropertyChain(:s :t) :s)
         InverseObjectProperties(:t :u)",
    );
    let checker = Checker::new(&onto).unwrap();
    let names = ["u", "new", "s", "t", "r"].map(|r| format!("urn:t#{r}"));
    let built = checker.automata(names.iter().map(String::as_str));
    let [u, new, s, t, r] = [0, 2, 4, 6, 8];
    let mut work = Work::full();
    let mut contains = |word: &[u32], sup| {
        let word: Vec<u32> = word.iter().map(|&r| built.of(r)).collect();
        built.contains(&word, built.of(sup), &mut work).unwrap()
    };
    assert!(contains(&[r], s) && contains(&[r, t], s) && contains(&[r, u ^ 1], s));
    assert!(contains(&[u, r ^ 1], s ^ 1) && contains(&[new], new) && contains(&[new ^ 1], new ^ 1));
    assert!(!contains(&[s], r) && !contains(&[r, u], s) && !contains(&[new], new ^ 1));
    assert!(!contains(&[new], s) && !contains(&[s], new));
    for r in 0..10 {
        assert_eq!(built.inverse[built.of(r) as usize], built.of(r ^ 1));
    }
    for a in 0..built.letters() as u32 {
        assert!(built.mirrored(a, &mut Work::full()).unwrap());
        assert_eq!(built.inverse[built.inverse[a as usize] as usize], a);
        assert_eq!(built.states(a).start, built.start[a as usize]);
    }
}

/// `n` individuals and a rule with `variables` variables that nothing joins.
fn unjoined_rule(n: usize, variables: usize) -> String {
    let mut body = String::from("SubClassOf(:A :B)\n");
    for i in 0..n {
        let _ = writeln!(body, "ClassAssertion(:A :i{i})");
    }
    let atom = |v| format!("ClassAtom(:A Variable(<urn:v{v}>))");
    let atoms: String = (0..variables).map(atom).collect::<Vec<_>>().join(" ");
    body + &format!("DLSafeRule(Body({atoms}) Head({}))", atom(0))
}

#[test]
fn the_assignments_of_a_rule_are_bounded_over_all_candidates() {
    let onto = parse(&unjoined_rule(300, 4));
    // One candidate uses the bound up, and no other is tried.
    let stopped = Nothing::NoModel(vec![Attempt::Failed(CheckFailure::RuleBound)]);
    assert_eq!(run(&onto, &Limits::default()).unwrap_err(), stopped);
    // Few enough assignments are searched.
    let report = report(&unjoined_rule(20, 3));
    assert!(report.certifies("A"));
}

#[test]
fn the_deadline_holds_within_a_rule() {
    let onto = parse(&unjoined_rule(300, 4));
    let candidate = &candidates(&onto, &Limits::default())[0];
    let mut checker = Checker::new(&onto).unwrap();
    checker.set_deadline(Some(Instant::now() + Duration::from_millis(50)));
    let stopped = checker.certify(candidate, u64::MAX, 1);
    assert_eq!(stopped.unwrap_err(), CheckFailure::Deadline);
}

#[test]
fn an_individual_that_only_a_rule_names_gets_an_element() {
    let atom = |c, i| format!("ClassAtom(:{c} :{i})");
    let (a, b) = (atom("A", "i"), atom("B", "j"));
    let body = format!("SubClassOf(:A :B) DLSafeRule(Body({a}) Head({b}))");
    let made = report(&body);
    assert!(made.certifies("A") && made.certifies("B"));
    // The checker judges the element: with an empty body, `:i` has to be in `:A`.
    let Nothing::NoModel(attempts) =
        nothing(&format!("SubClassOf(:A :B) DLSafeRule(Body() Head({a}))"))
    else {
        panic!("no candidate");
    };
    assert_eq!(
        attempts[0],
        Attempt::Failed(CheckFailure::IndividualRemoved)
    );
}

#[test]
fn a_certificate_that_leaves_nothing_open_ends_the_run() {
    let r = report("SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B :C)");
    assert_eq!(r.attempts, [Attempt::Checked]);
    assert!(r.certificate.certified() == 3 && r.open.values().all(Vec::is_empty));
    // One pair is open: `:A` is below `:E` by cases.
    let r = report("SubClassOf(:A ObjectUnionOf(:C :D)) SubClassOf(:C :E) SubClassOf(:D :E)");
    assert!(r.attempts.len() > 1);
}

#[test]
fn object_one_of_holds_the_elements_of_its_individuals() {
    // `:A` is `{i, j}`, so both are in `:B`, and `:i` alone is in `:C`.
    let r = report(
        "EquivalentClasses(:A ObjectOneOf(:i :j)) SubClassOf(:A :B)
         EquivalentClasses(:C ObjectOneOf(:i)) SubClassOf(:D :B)
         DifferentIndividuals(:i :j)",
    );
    for (c, supers) in [
        ("A", vec!["A", "B"]),
        ("B", vec!["B"]),
        ("D", vec!["B", "D"]),
    ] {
        assert_eq!(r.supers(c), Some(supers.into_iter().collect()), "{c}");
    }
    assert_eq!(r.supers("C"), Some(["A", "B", "C"].into()));
    // Three different elements do not fit into two.
    let r = run(
        &parse(
            "SubClassOf(owl:Thing ObjectOneOf(:i :j)) DifferentIndividuals(:k :l :m)
             Declaration(Class(:A))",
        ),
        &Limits::default(),
    );
    assert!(matches!(r, Err(Nothing::NoModel(_))), "{r:?}");
}

#[test]
fn batches_certify_what_all_classes_together_do() {
    let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B ObjectUnionOf(:C :D))
                SubClassOf(:C :E) SubClassOf(:D :E) SubClassOf(:X :A) SubClassOf(:X :F)
                DisjointClasses(:F :E) SubClassOf(:Y :E) SubClassOf(:Y :F)
                SubClassOf(:Z ObjectSomeValuesFrom(ObjectInverseOf(:r) :F))";
    let onto = parse(body);
    let whole = run(&onto, &Limits::default()).expect("a model");
    for batch in 1..4 {
        let limits = Limits {
            batch,
            ..Limits::default()
        };
        let parts = run(&onto, &limits).expect("a model");
        // One order of choices is enough to certify a class, though not for every pair.
        assert!(parts.open.keys().eq(whole.open.keys()), "{batch}");
        for (c, open) in &whole.open {
            assert!(open.iter().all(|d| parts.open[c].contains(d)), "{batch}");
        }
        assert!(parts.attempts.len() > whole.attempts.len());
        assert!(!parts.certifies("Y") && parts.contradictions.is_empty());
    }
}

#[test]
fn batches_try_the_other_order_for_what_the_first_leaves_open() {
    // `C` and `D` each clash at a successor only. With one round, one order cannot do both.
    let body = "SubClassOf(:A ObjectUnionOf(:C :D)) SubClassOf(:B ObjectUnionOf(:C :D))
                SubClassOf(:A ObjectAllValuesFrom(:r :E)) SubClassOf(:B ObjectAllValuesFrom(:s :E))
                SubClassOf(:C ObjectSomeValuesFrom(:r :F)) SubClassOf(:D ObjectSomeValuesFrom(:s :F))
                DisjointClasses(:E :F)";
    let limits = Limits {
        batch: 1,
        max_choice_rounds: 1,
        ..Limits::default()
    };
    let r = run(&parse(body), &limits).expect("a model");
    assert!(r.certifies("A") && r.certifies("B"));
}

#[test]
fn a_bound_that_is_too_small_for_all_classes_leads_to_batches() {
    let mut body = String::new();
    for i in 0..200 {
        let _ = writeln!(body, "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :B{i}))");
    }
    let limits = Limits {
        max_contexts: 100,
        ..Limits::default()
    };
    let r = run(&parse(&body), &limits).expect("a model");
    assert_eq!(r.certificate.certified(), 400);
    assert!(r.attempts.contains(&Attempt::GaveUp(GaveUp::Contexts)));
}

/// `n` classes in a chain of successors, the last with a clash.
fn chain(n: usize) -> String {
    let mut body = String::new();
    for i in 0..n {
        let _ = writeln!(
            body,
            "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :A{}))",
            i + 1
        );
    }
    let _ = write!(
        body,
        "SubClassOf(:A{n} ObjectSomeValuesFrom(:q :B)) DisjointClasses(:A{n} :C)
         SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:q) :C))"
    );
    body
}

/// [`run`] with a closure that does not have the clashes itself: while proofs are recorded, the
/// saturation has no contexts for inverse roles (`RUSTDL_SAT_INVERSE`).
fn run_without_contexts(body: &str, limits: &Limits) -> Result<Report, Nothing> {
    let onto = parse(body);
    let internal = convert_ontology(&onto).unwrap();
    let plain = owl_dl_saturation::SaturateConfig {
        record_proofs: true,
    };
    let (closure, _) = owl_dl_saturation::saturate_with_config(&internal, &plain);
    run_on(Checker::new(&onto).unwrap(), &internal, &closure, limits)
}

#[test]
fn the_ways_to_the_clashes_are_walked_shortest_first_within_a_bound() {
    let report = |body: &str| run_without_contexts(body, &Limits::default()).unwrap();
    let r = report(&chain(50));
    let steps = |r: &Report, i: usize| {
        let c = r.classes.iter().position(|c| *c == format!("urn:t#A{i}"));
        r.clash_axioms[&(c.expect("a class") as u32)].len()
    };
    assert!((0..=50).all(|i| steps(&r, i) == 53 - i));
    // The ways of all classes together have about twelve million axioms.
    let r = report(&chain(5_000));
    assert_eq!(r.clashing.len(), 5_001);
    assert_eq!(
        (steps(&r, 5_000), steps(&r, 4_900), steps(&r, 0)),
        (3, 103, 0)
    );
    assert!(r.clash_axioms.values().map(Vec::len).sum::<usize>() < 5_000_000);
}

#[test]
fn too_many_individuals_end_the_batches() {
    let mut body = String::new();
    for i in 0..300 {
        let _ = writeln!(
            body,
            "ClassAssertion(:A :i{i}) SubClassOf(:B{i} ObjectUnionOf(:C :D))"
        );
    }
    let limits = Limits {
        max_contexts: 200,
        ..Limits::default()
    };
    let r = run(&parse(&body), &limits);
    let twice = vec![Attempt::GaveUp(GaveUp::Contexts); 2];
    assert_eq!(r, Err(Nothing::NoModel(twice)));
}

#[test]
fn batches_end_when_the_smallest_are_too_large() {
    // Any class needs more elements than there may be.
    let mut body = String::new();
    for i in 0..300 {
        let _ = writeln!(body, "SubClassOf(:A{i} :A)");
    }
    body.push_str("SubClassOf(:A ObjectMinCardinality(100 :r :B))");
    let limits = Limits {
        max_contexts: 50,
        ..Limits::default()
    };
    let Err(Nothing::NoModel(attempts)) = run(&parse(&body), &limits) else {
        panic!("too many elements");
    };
    // All together, down to the smallest size by halves, and two more of these.
    assert!(attempts.len() <= 12, "{attempts:?}");
}

#[test]
fn clashes_are_reported_without_a_model() {
    // Nothing can be checked, but the clash is known.
    let limits = Limits {
        max_check_work: 1,
        ..Limits::default()
    };
    let r = run_without_contexts(&chain(3), &limits).expect("clashes");
    assert_eq!((r.certificate.certified(), r.clashing.len()), (0, 4));
    assert!(r.clash_axioms.values().all(|axioms| axioms.len() >= 3));
    assert!(r.attempts.iter().all(|a| matches!(a, Attempt::Failed(_))));
}
