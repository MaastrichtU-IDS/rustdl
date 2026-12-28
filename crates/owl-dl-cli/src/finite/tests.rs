#![allow(clippy::unwrap_used)]

use super::*;

pub(super) fn document(body: &str) -> String {
    format!(
        "Prefix(:=<urn:t:>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>) Ontology({body})"
    )
}
pub(super) fn parse(body: &str) -> Ontology {
    read_in_memory(
        &mut document(body).as_bytes(),
        crate::ParserConfiguration::default(),
    )
    .unwrap()
    .0
}
pub(super) fn args(query: &[&str], max_size: u8) -> Args {
    Args {
        file: PathBuf::new(),
        query: query.iter().map(|x| (*x).into()).collect(),
        max_size: Some(max_size),
        timeout_ms: Some(10000),
        write_certificate: None,
        check_certificate: None,
        json: false,
        model: true,
    }
}
fn answer(body: &str, query: &[&str], max_size: u8) -> Outcome {
    diagnose(&args(query, max_size), document(body).as_bytes(), None).unwrap()
}

// One logical axiom per document. Every starting interpretation is hand
// written, independent of both SAT and its decoding.
#[test]
fn single_axiom_mutations() {
    type Case = (&'static str, fn(&mut Model));
    let cases: &[Case] = &[
        ("SubClassOf(:A :B)", |m| m.clear("B")),
        ("EquivalentClasses(:A :B :C)", |m| m.clear("C")),
        ("DisjointClasses(:A :D :E)", |m| m.add("E", 1)),
        ("SameIndividual(:a :alias)", |m| m.move_to("alias", 1)),
        ("DifferentIndividuals(:a :b :c)", |m| m.move_to("c", 1)),
        ("ObjectPropertyAssertion(:r :a :b)", |m| m.toggle("r", 0, 1)),
        ("NegativeObjectPropertyAssertion(:r :b :a)", |m| {
            m.toggle("r", 1, 0);
        }),
        ("ObjectPropertyDomain(:r :A)", |m| m.toggle("r", 1, 0)),
        ("ObjectPropertyRange(:r :D)", |m| m.toggle("r", 0, 0)),
        ("SubObjectPropertyOf(:r :s)", |m| m.toggle("s", 0, 1)),
        ("SubObjectPropertyOf(ObjectPropertyChain(:r :q) :t)", |m| {
            m.toggle("t", 0, 2);
        }),
        ("TransitiveObjectProperty(:t)", |m| m.toggle("t", 0, 2)),
        ("IrreflexiveObjectProperty(:r)", |m| m.toggle("r", 1, 1)),
        ("SymmetricObjectProperty(:s)", |m| m.toggle("s", 1, 0)),
        ("EquivalentObjectProperties(:r :u)", |m| m.toggle("u", 0, 1)),
        ("InverseObjectProperties(:r :v)", |m| m.toggle("v", 1, 0)),
        ("ClassAssertion(:A :a)", |m| m.clear("A")),
        ("ClassAssertion(ObjectComplementOf(:D) :a)", |m| {
            m.add("D", 0);
        }),
        ("ClassAssertion(ObjectIntersectionOf(:A :B :C) :a)", |m| {
            m.clear("B");
        }),
        ("ClassAssertion(ObjectUnionOf(:D :E :A) :a)", |m| {
            m.clear("A");
        }),
        ("ClassAssertion(ObjectOneOf(:b :alias) :a)", |m| {
            m.move_to("alias", 2);
        }),
        ("ClassAssertion(ObjectHasValue(:r :b) :a)", |m| {
            m.move_to("b", 2);
        }),
        ("ClassAssertion(ObjectHasSelf(:w) :a)", |m| {
            m.toggle("w", 0, 0);
        }),
        ("ClassAssertion(ObjectSomeValuesFrom(:r :D) :a)", |m| {
            m.clear("D");
        }),
        ("ClassAssertion(ObjectAllValuesFrom(:r :D) :a)", |m| {
            m.toggle("r", 0, 2);
        }),
        (
            "ClassAssertion(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) :b)",
            |m| m.clear("A"),
        ),
        (
            "ClassAssertion(ObjectMinCardinality(2 :t owl:Thing) :a)",
            |m| m.toggle("t", 0, 1),
        ),
        ("ClassAssertion(ObjectMaxCardinality(1 :t :D) :a)", |m| {
            m.add("D", 2);
        }),
        ("ClassAssertion(ObjectExactCardinality(1 :t :D) :a)", |m| {
            m.clear("D");
        }),
        (
            "SubClassOf(owl:Thing ObjectSomeValuesFrom(owl:topObjectProperty :D))",
            |m| m.clear("D"),
        ),
        ("SubClassOf(:F owl:Nothing)", |m| m.add("F", 1)),
        (
            "SubObjectPropertyOf(:empty owl:bottomObjectProperty)",
            |m| m.toggle("empty", 0, 1),
        ),
    ];
    for &(body, mutate) in cases {
        let onto = parse(body);
        let mut m = example();
        assert!(m.check(&onto, &[]).is_ok(), "initial {body}");
        mutate(&mut m);
        assert!(m.check(&onto, &[]).is_err(), "mutation {body}");
        let Outcome::Checked { model: Some(m), .. } = answer(body, &[], 3) else {
            panic!("search {body}")
        };
        // Covers each constructor: search and screen must agree on the names.
        let bytes = document(body);
        let saved = certificate::encode(&m, bytes.as_bytes(), &[]).unwrap();
        let checked = diagnose(&args(&[], 3), bytes.as_bytes(), Some(saved.as_bytes()));
        assert!(
            matches!(checked, Ok(Outcome::Checked { .. })),
            "certificate {body} {checked:?}"
        );
    }
}
pub(super) fn key(x: &str) -> String {
    format!("urn:t:{x}")
}
impl Model {
    fn clear(&mut self, c: &str) {
        self.classes.remove(&key(c));
    }
    fn add(&mut self, c: &str, i: usize) {
        self.classes.entry(key(c)).or_default().insert(i);
    }
    fn move_to(&mut self, x: &str, i: usize) {
        self.individuals.insert(key(x), i);
    }
    fn toggle(&mut self, p: &str, i: usize, j: usize) {
        let edges = self.properties.entry(key(p)).or_default();
        if !edges.remove(&(i, j)) {
            edges.insert((i, j));
        }
    }
}
fn example() -> Model {
    let mut m = Model {
        size: 3,
        ..Model::default()
    };
    for (x, i) in [("A", 0), ("B", 0), ("C", 0), ("D", 1), ("E", 2)] {
        m.add(x, i);
    }
    for (x, i) in [("a", 0), ("alias", 0), ("b", 1), ("c", 2)] {
        m.move_to(x, i);
    }
    for (p, i, j) in [
        ("r", 0, 1),
        ("s", 0, 1),
        ("s", 1, 0),
        ("q", 1, 2),
        ("t", 0, 1),
        ("t", 1, 2),
        ("t", 0, 2),
        ("u", 0, 1),
        ("v", 1, 0),
        ("w", 0, 0),
    ] {
        m.toggle(p, i, j);
    }
    m
}
#[test]
fn checker_requires_valid_domain_names_and_query() {
    let onto = parse("ClassAssertion(:A :a)");
    let mut m = example();
    assert!(m.check(&onto, &[key("A"), key("D")]).is_ok());
    assert!(m.check(&onto, &[key("A"), key("B")]).is_err());
    assert!(m.check(&onto, &[key("F")]).is_err());
    m.individuals.clear();
    assert!(m.check(&onto, &[]).is_err());
    m.move_to("a", 3);
    assert!(m.check(&onto, &[]).is_err());
    m.size = 0;
    assert!(m.check(&parse(""), &[]).is_err());
}
#[test]
fn names_are_neither_forced_together_nor_forced_apart() {
    let body = "DifferentIndividuals(:a :b) SameIndividual(:a :c) ObjectPropertyAssertion(:r :a :b) NegativeObjectPropertyAssertion(:r :b :c) ClassAssertion(ObjectOneOf(:c) :a)";
    assert!(matches!(answer(body, &[], 1), Outcome::NoModelUpTo { .. }));
    let Outcome::Checked {
        model: Some(m),
        size: 2,
        ..
    } = answer(body, &[], 2)
    else {
        panic!("expected size two")
    };
    assert_eq!(m.individuals[&key("a")], m.individuals[&key("c")]);
    assert_ne!(m.individuals[&key("a")], m.individuals[&key("b")]);
}
#[test]
fn bounded_outcomes() {
    // A total injection with a point outside the image. Successor on
    // the naturals works, but no finite nonempty domain can work.
    let infinite = "SubClassOf(owl:Thing ObjectExactCardinality(1 :r owl:Thing)) SubClassOf(owl:Thing ObjectMaxCardinality(1 ObjectInverseOf(:r) owl:Thing)) ClassAssertion(ObjectMaxCardinality(0 ObjectInverseOf(:r) owl:Thing) :a)";
    for body in [
        infinite,
        "ClassAssertion(ObjectMinCardinality(5 :r :A) :a)",
        "ClassAssertion(ObjectExactCardinality(5 :r :A) :a)",
        "ClassAssertion(:A :a) ClassAssertion(:B :a) DisjointClasses(:A :B)",
        "ObjectPropertyAssertion(:r :a :b) NegativeObjectPropertyAssertion(:r :a :b)",
        "ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:s :b :c) SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) NegativeObjectPropertyAssertion(:t :a :c)",
        "ObjectPropertyAssertion(:r :a :b) ObjectPropertyAssertion(:r :b :c) TransitiveObjectProperty(:r) NegativeObjectPropertyAssertion(:r :a :c)",
        "InverseObjectProperties(:r :s) ObjectPropertyAssertion(:r :a :b) NegativeObjectPropertyAssertion(:s :b :a)",
    ] {
        assert!(
            matches!(answer(body, &[], 4), Outcome::NoModelUpTo { max_size: 4 }),
            "{body}"
        );
    }
    assert!(matches!(
        answer("ClassAssertion(ObjectExactCardinality(3 :r :A) :a)", &[], 3),
        Outcome::Checked { size: 3, .. }
    ));
    assert!(matches!(
        answer("SubClassOf(:A :B)", &["urn:t:A", "urn:t:B"], 2),
        Outcome::NoModelUpTo { .. }
    ));
    assert!(matches!(
        answer("", &[BOTTOM], 2),
        Outcome::NoModelUpTo { .. }
    ));
}

/// Conversion applies a SWRL rule; the search and the checker read the source and do not.
#[test]
fn a_rule_is_refused_although_conversion_applies_it() {
    let body = "ClassAssertion(:A :a) \
                DLSafeRule(Body(ClassAtom(:A Variable(:x))) Head(ClassAtom(:B Variable(:x))))";
    let ir = owl_dl_core::convert::convert_ontology(&parse(body)).unwrap();
    assert!(ir.dropped.is_empty());
    assert!(matches!(answer(body, &[], 1), Outcome::Unsupported { .. }));
}

#[test]
fn conversion_losses_are_rejected_even_when_screened_first() {
    let bad = "DataSomeValuesFrom(:p DataComplementOf(DataUnionOf(xsd:integer xsd:string)))";
    for body in [
        r#"Annotation(<urn:rustdl:parse:unmapped-triples> "1")"#,
        r#"Annotation(<urn:rustdl:parse:unmapped-structures> "1")"#,
        r#"Annotation(<urn:rustdl:parse:logical-header> "1")"#,
        r#"Annotation(<urn:rustdl:parse:annotation-data-punning> "1")"#,
        "Import(<urn:missing>)",
        "DLSafeRule(Body(BuiltInAtom(:f Variable(:v))) Head(ClassAtom(:B :a)))",
        "HasKey(:A (:r) ())",
        "SubClassOf(:A BAD)",
        "EquivalentClasses(:A BAD)",
        "DisjointClasses(:A BAD)",
        "DisjointUnion(:A :B BAD)",
        "ClassAssertion(BAD :a)",
        "ObjectPropertyDomain(:r BAD)",
        "ObjectPropertyRange(:r BAD)",
        "DataPropertyDomain(:p BAD)",
        "DataPropertyRange(:p DataComplementOf(DataUnionOf(xsd:integer xsd:string)))",
        r#"DataPropertyAssertion(:p :a "0F"^^xsd:hexBinary)"#,
        r#"NegativeDataPropertyAssertion(:p :a "0F"^^xsd:hexBinary)"#,
        "DatatypeDefinition(:T xsd:integer)",
        "DataPropertyRange(:p xsd:date)",
        "DataPropertyRange(:p <http://www.w3.org/1999/02/22-rdf-syntax-ns#langString>)",
    ] {
        let body = body.replace("BAD", bad);
        let ir = owl_dl_core::convert::convert_ontology(&parse(&body)).unwrap();
        let dropped = ir.dropped.by_kind();
        assert!(!dropped.is_empty(), "fixture must actually drop {body}");
        let Outcome::Unsupported { reasons } = answer(&body, &[], 1) else {
            panic!("{body}")
        };
        let syntax = screen(&parse(&body));
        if syntax.reasons.is_empty() {
            assert!(
                dropped.keys().all(|k| reasons.contains(k)),
                "{body} {reasons:?}"
            );
        } else {
            assert_eq!(reasons, syntax.reasons.into_iter().collect::<Vec<_>>());
        }
    }
}
#[test]
fn unsupported_even_without_conversion_loss() {
    for body in [
        "FunctionalObjectProperty(:r)",
        "Declaration(DataProperty(:p))",
        "SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))",
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s :t) :u)",
        "ClassAssertion(:A _:x)",
        "DisjointClasses(:A :A)",
    ] {
        assert!(
            matches!(answer(body, &[], 1), Outcome::Unsupported { .. }),
            "{body}"
        );
    }
}
