//! One refusal per kind the checker does not evaluate, each next to a class that would
//! otherwise be certified.

use super::{Checker, Limits, Nothing, Refusal, parse, parse_document, report, run};

fn refusal(body: &str) -> Refusal {
    let onto = parse(&format!("Declaration(Class(:Good)) {body}"));
    let refusal = Checker::new(&onto).expect_err(body);
    let run = run(&onto, &Limits::default());
    assert_eq!(run.unwrap_err(), Nothing::Refused(refusal.clone()));
    refusal
}

/// The kinds among `cases` that are not refused under their name.
fn accepted<'a>(cases: &[(&'a str, String)]) -> Vec<&'a str> {
    let refused = |(kind, body): &&(&'a str, String)| {
        let got = Checker::new(&parse(&format!("Declaration(Class(:Good)) {body}")));
        !got.is_err_and(|r| r.to_string() == format!("unsupported: {kind}"))
    };
    cases.iter().filter(refused).map(|z| z.0).collect()
}

#[test]
fn unsupported_axioms_are_refused_by_name() {
    let cases = [
        ("SameIndividual", "SameIndividual(:i :j)"),
        ("HasKey", "HasKey(:A (:r) ())"),
        ("SubDataPropertyOf", "SubDataPropertyOf(:d :e)"),
        (
            "EquivalentDataProperties",
            "EquivalentDataProperties(:d :e)",
        ),
        ("DisjointDataProperties", "DisjointDataProperties(:d :e)"),
        ("DataPropertyDomain", "DataPropertyDomain(:d :A)"),
        ("DataPropertyRange", "DataPropertyRange(:d xsd:integer)"),
        ("FunctionalDataProperty", "FunctionalDataProperty(:d)"),
        (
            "DatatypeDefinition",
            "Declaration(Datatype(:t)) DatatypeDefinition(:t xsd:integer)",
        ),
        (
            "DataPropertyAssertion",
            "DataPropertyAssertion(:d :i \"1\"^^xsd:integer)",
        ),
        (
            "NegativeDataPropertyAssertion",
            "NegativeDataPropertyAssertion(:d :i \"1\"^^xsd:integer)",
        ),
        (
            "DataPropertyAtom",
            "DLSafeRule(Body(DataPropertyAtom(:d Variable(:x) Variable(:y))) \
             Head(ClassAtom(:B Variable(:x))))",
        ),
        (
            "DataRangeAtom",
            "DLSafeRule(Body(DataRangeAtom(xsd:integer Variable(:x))) Head())",
        ),
        (
            "BuiltInAtom",
            "DLSafeRule(Body(BuiltInAtom(<http://www.w3.org/2003/11/swrlb#lessThan> \
             Variable(:x) Variable(:y))) Head())",
        ),
    ]
    .map(|(kind, body)| (kind, body.to_owned()));
    assert_eq!(accepted(&cases), [""; 0]);
    let import = "Ontology(<urn:t>\nImport(<urn:other>)\nDeclaration(Class(<urn:t#A>))\n)";
    let refusal = Checker::new(&parse_document(import)).unwrap_err();
    assert_eq!(refusal, Refusal::Unsupported("Import"));
}

#[test]
fn unsupported_expressions_are_refused_by_name() {
    let mut cases = Vec::new();
    for (kind, c) in [
        ("ObjectOneOf", "ObjectOneOf(:i)"),
        ("ObjectHasValue", "ObjectHasValue(:r :i)"),
        ("DataSomeValuesFrom", "DataSomeValuesFrom(:d xsd:integer)"),
        ("DataAllValuesFrom", "DataAllValuesFrom(:d xsd:integer)"),
        ("DataHasValue", "DataHasValue(:d \"1\"^^xsd:integer)"),
        ("DataMinCardinality", "DataMinCardinality(1 :d xsd:integer)"),
        ("DataMaxCardinality", "DataMaxCardinality(1 :d xsd:integer)"),
        (
            "DataExactCardinality",
            "DataExactCardinality(1 :d xsd:integer)",
        ),
    ] {
        // At the top, below other constructors, and where it could do no harm.
        for body in [
            format!("SubClassOf(:A {c})"),
            format!("SubClassOf(:A ObjectUnionOf(owl:Thing ObjectAllValuesFrom(:r {c})))"),
            format!("ClassAssertion({c} :i)"),
        ] {
            cases.push((kind, body));
        }
    }
    assert_eq!(accepted(&cases), [""; 0]);
}

#[test]
fn built_in_roles_are_refused_except_above_an_inclusion() {
    let (top, bottom) = ("owl:topObjectProperty", "owl:bottomObjectProperty");
    for body in [
        "SubClassOf(:A ObjectSomeValuesFrom(ROLE :B))",
        "SubObjectPropertyOf(ROLE :r)",
        "SubObjectPropertyOf(ObjectPropertyChain(:r ROLE) :r)",
        "EquivalentObjectProperties(:r ROLE)",
        "InverseObjectProperties(:r ROLE)",
        "ObjectPropertyDomain(ROLE :A)",
        "TransitiveObjectProperty(ROLE)",
        "NegativeObjectPropertyAssertion(ROLE :i :j)",
    ] {
        assert_eq!(refusal(&body.replace("ROLE", top)), Refusal::UniversalRole);
        assert_eq!(refusal(&body.replace("ROLE", bottom)), Refusal::BottomRole);
    }
    assert_eq!(
        refusal(&format!("SubObjectPropertyOf(:r {bottom})")),
        Refusal::BottomRole
    );
    let r = report(&format!(
        "SubObjectPropertyOf(:r {top}) SubObjectPropertyOf(ObjectPropertyChain(:r :s) {top})
         SubClassOf(:A ObjectSomeValuesFrom(:r :B))"
    ));
    assert!(r.certifies("A") && r.certifies("B"));
}

#[test]
fn reserved_names_are_refused() {
    let onto = "Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\nOntology(<urn:t>\n\
                SubClassOf(<urn:t#A> rdfs:Resource)\n)";
    let got = Checker::new(&parse_document(onto)).unwrap_err();
    assert!(matches!(got, Refusal::ReservedName(_)), "{got}");
    let got = refusal("SubObjectPropertyOf(owl:sameAs :r)");
    assert!(matches!(got, Refusal::ReservedName(_)), "{got}");
}

#[test]
fn composite_roles_are_refused_where_simple_ones_are_needed() {
    let transitive = "TransitiveObjectProperty(:r) SubObjectPropertyOf(:r :s)";
    for body in [
        "SubClassOf(:A ObjectMinCardinality(2 :s :B))",
        "SubClassOf(:A ObjectMaxCardinality(1 ObjectInverseOf(:s) :B))",
        "SubClassOf(:A ObjectExactCardinality(1 :r :B))",
        "SubClassOf(:A ObjectHasSelf(:s))",
        "FunctionalObjectProperty(:s)",
        "InverseFunctionalObjectProperty(:r)",
        "IrreflexiveObjectProperty(:s)",
        "AsymmetricObjectProperty(:r)",
        "DisjointObjectProperties(:q :s)",
    ] {
        let got = refusal(&format!("{transitive} {body}"));
        assert!(matches!(got, Refusal::CompositeRole(_)), "{body}: {got}");
        assert!(Checker::new(&parse(body)).is_ok(), "{body}");
    }
}

#[test]
fn deep_nesting_is_refused() {
    // The parser has a limit of its own, so the expression is built directly.
    use horned_owl::model::{Build, ClassExpression, MutableOntology, RcStr, SubClassOf};
    let deep = |n: usize| {
        let b = Build::<RcStr>::new();
        let mut c = ClassExpression::Class(b.class("urn:t#B"));
        for _ in 0..n {
            c = ClassExpression::ObjectSomeValuesFrom {
                ope: b.object_property("urn:t#r").into(),
                bce: Box::new(c),
            };
        }
        let mut onto = parse("");
        onto.insert(SubClassOf {
            sub: b.class("urn:t#A").into(),
            sup: c,
        });
        onto
    };
    let refusal = Checker::new(&deep(400)).unwrap_err();
    assert!(matches!(refusal, Refusal::TooDeep(_)), "{refusal}");
    let r = run(&deep(150), &Limits::default()).unwrap();
    assert!(r.certifies("A"));
}

#[test]
fn lists_without_operands_are_refused() {
    use horned_owl::model::{
        Build, ClassExpression, Component, DisjointClasses, MutableOntology, RcStr, SubClassOf,
        SubObjectPropertyExpression, SubObjectPropertyOf,
    };
    let b = Build::<RcStr>::new();
    let below = |sup| {
        Component::SubClassOf(SubClassOf {
            sub: b.class("urn:t#A").into(),
            sup,
        })
    };
    let cases: [Component<RcStr>; 4] = [
        below(ClassExpression::ObjectUnionOf(Vec::new())),
        below(ClassExpression::ObjectIntersectionOf(Vec::new())),
        Component::DisjointClasses(DisjointClasses(Vec::new())),
        Component::SubObjectPropertyOf(SubObjectPropertyOf {
            sup: b.object_property("urn:t#r").into(),
            sub: SubObjectPropertyExpression::ObjectPropertyChain(Vec::new()),
        }),
    ];
    for case in cases {
        let mut onto = parse("Declaration(Class(:Good))");
        onto.insert(case.clone());
        let refusal = Checker::new(&onto).expect_err("a list without operands");
        let named = refusal.to_string() == "unsupported: a list without operands";
        assert!(named, "{case:?}: {refusal}");
    }
}
