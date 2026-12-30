//! Integration tests for repair suggestions.

use horned_owl::model::{Build, ClassExpression as CE, DeclareClass, MutableOntology, SubClassOf};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::justify::{
    Entailment, PreparedJustifier, entails, logical_axioms, ontology_from,
};
use owl_dl_reasoner::{find_repairs, find_repairs_prepared};

// X unsat via TWO independent justifications:
//   J1 = { X ⊑ A, X ⊑ B }   (A,B disjoint)
//   J2 = { X ⊑ C }          (C ⊑ ⊥ via C ⊑ D ⊓ ¬D)
// A repair must hit BOTH: e.g. {X⊑A, X⊑C} or {X⊑B, X⊑C}.
#[test]
fn repairs_hit_every_justification_and_verify() {
    let b = Build::new_rc();
    let cls = |iri: &str| CE::Class(b.class(iri));
    let mut o = SetOntology::new();
    for c in ["urn:X", "urn:A", "urn:B", "urn:C", "urn:D"] {
        o.insert(DeclareClass(b.class(c)));
    }
    o.insert(horned_owl::model::DisjointClasses(vec![
        cls("urn:A"),
        cls("urn:B"),
    ]));
    o.insert(SubClassOf {
        sub: cls("urn:X"),
        sup: cls("urn:A"),
    });
    o.insert(SubClassOf {
        sub: cls("urn:X"),
        sup: cls("urn:B"),
    });
    o.insert(SubClassOf {
        sub: cls("urn:C"),
        sup: CE::ObjectIntersectionOf(vec![
            cls("urn:D"),
            CE::ObjectComplementOf(Box::new(cls("urn:D"))),
        ]),
    });
    o.insert(SubClassOf {
        sub: cls("urn:X"),
        sup: cls("urn:C"),
    });

    let q = Entailment::Unsatisfiable {
        class: "urn:X".to_string(),
    };
    let r = find_repairs(&o, &q, 10).expect("repair");
    assert!(r.entailed, "X is unsatisfiable → entailed");
    assert!(!r.repairs.is_empty(), "must find at least one repair");

    let (fixed, logical) = logical_axioms(&o);
    for rep in &r.repairs {
        let kept: Vec<_> = logical
            .iter()
            .filter(|a| !rep.remove.contains(a))
            .cloned()
            .collect();
        let o2 = ontology_from(&fixed, &kept);
        assert!(
            !entails(&o2, &q).expect("entails"),
            "repair {:?} must break the unsatisfiability",
            rep.remove
        );
        assert!(
            rep.remove.len() >= 2,
            "must hit both independent justifications"
        );
    }
}

// Not entailed → entailed=false, no repairs.
#[test]
fn not_entailed_nothing_to_repair() {
    let b = Build::new_rc();
    let cls = |iri: &str| CE::Class(b.class(iri));
    let mut o = SetOntology::new();
    for c in ["urn:A", "urn:B"] {
        o.insert(DeclareClass(b.class(c)));
    }
    o.insert(SubClassOf {
        sub: cls("urn:A"),
        sup: cls("urn:B"),
    });
    let q = Entailment::Unsatisfiable {
        class: "urn:A".to_string(),
    };
    let r = find_repairs(&o, &q, 10).expect("repair");
    assert!(!r.entailed);
    assert!(r.repairs.is_empty());
}

type Rc = std::rc::Rc<str>;

// Real fixture: every repair of a pizza unsat class must verify (make it
// satisfiable). Ignored by default (corpus + SHOIN justify cost).
#[test]
#[ignore = "reads the curated corpus (ontologies/real/pizza.ofn)"]
fn repair_pizza_unsat_verifies() {
    let p = std::path::Path::new("../../ontologies/real/pizza.ofn");
    if !p.exists() {
        eprintln!("skip pizza.ofn (not present)");
        return;
    }
    let onto = read_ofn_fixture(p);
    let q = Entailment::Unsatisfiable {
        class: "http://www.co-ode.org/ontologies/pizza/pizza.owl#IceCream".to_string(),
    };
    let r = find_repairs(&onto, &q, 10).expect("repair");
    assert!(
        r.entailed && !r.repairs.is_empty(),
        "IceCream unsat → repairs exist"
    );
    let (fixed, logical) = logical_axioms(&onto);
    for rep in &r.repairs {
        let kept: Vec<_> = logical
            .iter()
            .filter(|a| !rep.remove.contains(a))
            .cloned()
            .collect();
        assert!(
            !entails(&ontology_from(&fixed, &kept), &q).expect("entails"),
            "every reported repair must break IceCream's unsatisfiability"
        );
    }
    eprintln!(
        "pizza IceCream: {} repair(s), complete={}",
        r.repairs.len(),
        r.complete
    );
}

fn read_ofn_fixture(p: &std::path::Path) -> SetOntology<Rc> {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    let mut reader = std::io::BufReader::new(std::fs::File::open(p).expect("open fixture"));
    let (o, _): (SetOntology<Rc>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    o
}

// `find_repairs` delegates to `find_repairs_prepared`, and `report` calls the
// prepared form directly with a justifier it also justifies from — so pin that the
// two entry points agree on every field, including the not-entailed verdict.
#[test]
fn prepared_repairs_match_the_one_shot_function() {
    let b = Build::new_rc();
    let cls = |iri: &str| CE::Class(b.class(iri));
    let mut o = SetOntology::new();
    for c in ["urn:X", "urn:A", "urn:B", "urn:C"] {
        o.insert(DeclareClass(b.class(c)));
    }
    o.insert(horned_owl::model::DisjointClasses(vec![
        cls("urn:A"),
        cls("urn:B"),
    ]));
    o.insert(SubClassOf {
        sub: cls("urn:X"),
        sup: cls("urn:A"),
    });
    o.insert(SubClassOf {
        sub: cls("urn:X"),
        sup: cls("urn:B"),
    });

    let prepared = PreparedJustifier::prepare(&o);
    for (label, q) in [
        (
            "entailed",
            Entailment::Unsatisfiable {
                class: "urn:X".to_string(),
            },
        ),
        (
            "not entailed",
            Entailment::Unsatisfiable {
                class: "urn:C".to_string(),
            },
        ),
    ] {
        let cold = find_repairs(&o, &q, 10).expect("repair");
        let warm = find_repairs_prepared(&prepared, &q, 10).expect("prepared repair");
        assert_eq!(cold.entailed, warm.entailed, "{label}: entailed");
        assert_eq!(cold.complete, warm.complete, "{label}: complete");
        assert_eq!(
            cold.dropped_unverified, warm.dropped_unverified,
            "{label}: dropped_unverified"
        );
        assert_eq!(cold.repairs, warm.repairs, "{label}: repairs");
    }
}

/// `Repair::certain` of each repair (by a word of its axioms), and `Repairs::complete`.
fn certain(body: &str, q: &Entailment, max: usize) -> (Vec<(String, bool)>, bool) {
    let src = format!(
        "Prefix(:=<urn:t#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
         Ontology(<urn:t> Declaration(Class(:C)) Declaration(Class(:U))
         Declaration(DataProperty(:d)) Declaration(DataProperty(:e))
         Declaration(NamedIndividual(:a)) {body})"
    );
    let o: SetOntology<horned_owl::model::RcStr> = horned_owl::io::ofn::reader::read(
        &mut std::io::Cursor::new(src),
        horned_owl::io::ParserConfiguration::default(),
    )
    .expect("parses")
    .0;
    let r = find_repairs(&o, q, max).expect("repairs");
    let marks = r.repairs.iter();
    let marks = marks.map(|r| (format!("{:?}", r.remove), r.certain));
    (marks.collect(), r.complete)
}

fn mark(marks: &[(String, bool)], word: &str) -> bool {
    marks.iter().find(|(r, _)| r.contains(word)).expect(word).1
}

/// Only what is left has the risk: with the range, `C` has no value of `d`; without it, two
/// at most, so `C ⊑ U` still holds (`HermiT` says so).
#[test]
fn a_repair_that_brings_the_risk_is_not_certain() {
    let body = "DataPropertyRange(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))
         SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality(2 :d)) :U)
         SubClassOf(:C DataAllValuesFrom(:d DataOneOf(\"a\"@en \"b\"@en)))";
    let q = Entailment::SubClassOf {
        sub: "urn:t#C".into(),
        sup: "urn:t#U".into(),
    };
    let (marks, complete) = certain(body, &q, 10);
    assert!(!mark(&marks, "DataPropertyRange"), "{marks:?}");
    assert!(mark(&marks, "DataMaxCardinality"), "{marks:?}");
    assert!(!complete);
    // A repair that `max` cuts off may be the one that is not certain.
    assert!(!certain(body, &q, 1).1);
}

/// Only the axiom that asks the query brings the risk: `a` has two of the values 1 and 2.
#[test]
fn a_query_that_brings_the_risk_leaves_no_repair_certain() {
    let q = Entailment::DataPropertyValue {
        source: "urn:t#a".into(),
        prop: "urn:t#d".into(),
        value_lexical: "1".into(),
        value_datatype: "http://www.w3.org/2001/XMLSchema#integer".into(),
    };
    let value = "DataPropertyAssertion(:d :a \"1\"^^xsd:integer)";
    let two = "ClassAssertion(DataMinCardinality(2 :d
         DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer)) :a)";
    let (marks, complete) = certain(&format!("{value} {two}"), &q, 10);
    assert_eq!((marks.len(), marks[0].1, complete), (1, false, false));
    let (marks, complete) = certain(value, &q, 10);
    assert_eq!((marks.len(), marks[0].1, complete), (1, true, true));
}

/// The other queries that add data axioms. `justify` answers them only with a counterexample
/// that needs no cases; then only a risk in what is left puts the repair in doubt.
#[test]
fn a_repair_of_a_data_property_axiom_is_certain_without_the_risk() {
    let (sub, sup) = ("urn:t#d".to_string(), "urn:t#e".to_string());
    let kinds = [
        (
            "SubDataPropertyOf(:d :e)",
            Entailment::SubDataProperty {
                sub: sub.clone(),
                sup: sup.clone(),
            },
        ),
        (
            "EquivalentDataProperties(:d :e)",
            Entailment::EquivalentDataProperties {
                a: sub.clone(),
                b: sup.clone(),
            },
        ),
        (
            "DisjointDataProperties(:d :e)",
            Entailment::DisjointDataProperties { a: sub, b: sup },
        ),
    ];
    let range = "DataPropertyRange(:d DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))";
    let risk =
        "SubClassOf(:C DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer \"5\"^^xsd:integer)))
         SubClassOf(DataHasValue(:d \"1\"^^xsd:integer) :U)";
    for (axiom, q) in kinds {
        let (marks, complete) = certain(&format!("{axiom} {range}"), &q, 10);
        assert_eq!((marks.len(), marks[0].1), (1, true), "{axiom}");
        assert!(complete, "{axiom}");
        let (marks, complete) = certain(&format!("{axiom} {range} {risk}"), &q, 10);
        assert_eq!(
            (marks.len(), marks[0].1, complete),
            (1, false, false),
            "{axiom}"
        );
    }
}

/// Where the ontology itself has the risk, the list is not called complete, though its only
/// repair takes the risk away.
#[test]
fn a_list_is_not_complete_where_the_ontology_has_the_risk() {
    let body = "Declaration(Class(:V))
         SubClassOf(:C ObjectIntersectionOf(:U
           DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer \"5\"^^xsd:integer))))
         SubClassOf(DataHasValue(:d \"1\"^^xsd:integer) :V)";
    let q = Entailment::SubClassOf {
        sub: "urn:t#C".into(),
        sup: "urn:t#U".into(),
    };
    let (marks, complete) = certain(body, &q, 10);
    assert_eq!((marks.len(), marks[0].1, complete), (1, true, false));
}
