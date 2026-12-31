#![allow(clippy::unwrap_used)]
//! Skipping the data scans against running them all.
use super::*;
use horned_owl::io::ParserConfiguration;
use horned_owl::model::RcStr;
use std::cell::RefCell;

const BOTH: DataPremises = DataPremises {
    on_class: true,
    assertion: true,
};

/// Each axiom, and whether it is a premise on a class (`c`), an asserted value (`v`) or
/// neither (`-`).
const AXIOMS: &[(char, &str)] = &[
    ('c', "SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))"),
    (
        'c',
        "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:integer xsd:minInclusive \"5\"^^xsd:integer)))",
    ),
    (
        'c',
        "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:integer xsd:maxInclusive \"3\"^^xsd:integer)))",
    ),
    ('c', "SubClassOf(:B DataHasValue(:q \"x\"))"),
    ('c', "SubClassOf(:B DataMinCardinality(2 :p))"),
    ('c', "SubClassOf(:A DataExactCardinality(3 :q))"),
    (
        'c',
        "SubClassOf(:B ObjectIntersectionOf(:C ObjectIntersectionOf(:A DataMinCardinality(2 :q))))",
    ),
    (
        'c',
        "EquivalentClasses(:C ObjectIntersectionOf(:A DataSomeValuesFrom(:p xsd:string)))",
    ),
    (
        'c',
        "EquivalentClasses(:C DataHasValue(:p \"1\"^^xsd:integer) DataHasValue(:p \"1\"^^xsd:integer))",
    ),
    ('v', "DataPropertyAssertion(:p :i \"1\"^^xsd:integer)"),
    ('v', "DataPropertyAssertion(:p :i \"x\")"),
    ('v', "DataPropertyAssertion(:q :i \"x\")"),
    ('v', "DataPropertyAssertion(:q _:b \"y\"@en)"),
    ('v', "DataPropertyAssertion(:p :i \"y\")"),
    ('-', "SubClassOf(:A DataMaxCardinality(1 :p))"),
    ('-', "SubClassOf(:B DataMaxCardinality(1 :q xsd:string))"),
    ('-', "SubClassOf(:A DataAllValuesFrom(:p xsd:string))"),
    (
        '-',
        "SubClassOf(:A ObjectSomeValuesFrom(:r DataSomeValuesFrom(:p xsd:integer)))",
    ),
    (
        '-',
        "SubClassOf(:A ObjectUnionOf(:B DataHasValue(:p \"x\")))",
    ),
    ('-', "SubClassOf(DataSomeValuesFrom(:p rdfs:Literal) :D)"),
    ('-', "SubClassOf(DataMinCardinality(1 :q) :D)"),
    (
        '-',
        "SubClassOf(ObjectIntersectionOf(:A DataHasValue(:p \"x\")) :D)",
    ),
    ('-', "SubClassOf(:A :B)"),
    ('-', "SubClassOf(:B ObjectIntersectionOf(:A :C))"),
    ('-', "EquivalentClasses(:D ObjectIntersectionOf(:A :B))"),
    ('-', "ClassAssertion(:A :i)"),
    ('-', "ClassAssertion(DataMinCardinality(2 :p) :i)"),
    ('-', "NegativeDataPropertyAssertion(:p :i \"x\")"),
    ('-', "DataPropertyDomain(:p :D)"),
    ('-', "DataPropertyDomain(:q ObjectUnionOf(:C :D))"),
    ('-', "DataPropertyRange(:p xsd:integer)"),
    (
        '-',
        "DataPropertyRange(:p DatatypeRestriction(xsd:integer xsd:minInclusive \"5\"^^xsd:integer))",
    ),
    ('-', "DataPropertyRange(:q DataOneOf(\"y\" \"z\"))"),
    (
        '-',
        "DataPropertyRange(:q DatatypeRestriction(xsd:string xsd:pattern \"[a-z]+\"))",
    ),
    ('-', "FunctionalDataProperty(:p)"),
    ('-', "FunctionalDataProperty(:q)"),
    ('-', "SubDataPropertyOf(:p :q)"),
    ('-', "EquivalentDataProperties(:p :q)"),
    ('-', "DisjointDataProperties(:p :q)"),
    ('-', "HasKey(:A () (:p))"),
    (
        '-',
        "DatatypeDefinition(:t DatatypeRestriction(xsd:integer xsd:minInclusive \"5\"^^xsd:integer))",
    ),
    ('-', "AnnotationAssertion(:p :A \"1\"^^xsd:integer)"),
    ('-', "SubClassOf(Annotation(:p \"x\") :C :D)"),
    (
        '-',
        "DLSafeRule(Body(DataPropertyAtom(:p Variable(:x) \"x\")) Head(ClassAtom(:D Variable(:x))))",
    ),
    (
        '-',
        "DLSafeRule(Body(ClassAtom(DataSomeValuesFrom(:p xsd:integer) Variable(:x))) Head(ClassAtom(:D Variable(:x))))",
    ),
];

fn parse(axioms: &[&str]) -> SetOntology<RcStr> {
    let text = format!(
        "Prefix(:=<http://t/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Ontology(<http://t>\nDeclaration(DataProperty(:p))\nDeclaration(DataProperty(:q))\n\
         Declaration(ObjectProperty(:r))\n{}\n)",
        axioms.join("\n")
    );
    let read = horned_owl::io::ofn::reader::read(
        &mut std::io::Cursor::new(text.as_bytes()),
        ParserConfiguration::default(),
    );
    match read {
        Ok((onto, _)) => onto,
        Err(e) => panic!("{e}\n{text}"),
    }
}

/// Axioms, domain unions, interned classes.
type Derived = (Vec<Axiom>, Vec<(ClassId, Vec<ClassId>)>, Vec<ClassId>);

/// What the two passes return for `premises`, and the classes they intern, in order.
fn derived(premises: DataPremises, onto: &SetOntology<RcStr>) -> Derived {
    let mut vocab = Vocabulary::new();
    for c in ["A", "B", "C", "D"] {
        vocab.intern_class(&format!("http://t/{c}"));
    }
    let interned = RefCell::new(Vec::new());
    let axioms = derive_from_premises(
        premises,
        onto,
        &vocab,
        ConceptId::new(0),
        ConceptId::new(1),
        |c| {
            interned.borrow_mut().push(c);
            ConceptId::new(2 + c.index())
        },
    );
    let unions = domain_unions_from_premises(premises, onto, &vocab);
    (axioms, unions, interned.into_inner())
}

#[test]
fn each_axiom_is_the_premise_it_is_listed_as() {
    for (kind, axiom) in AXIOMS {
        let onto = parse(&[axiom]);
        let expected = DataPremises {
            on_class: *kind == 'c',
            assertion: *kind == 'v',
        };
        assert_eq!(DataPremises::of(&onto), expected, "{axiom}");
    }
}

/// All data content that is no premise, together: every scan runs and finds nothing.
#[test]
fn without_a_premise_the_scans_derive_nothing() {
    let axioms: Vec<&str> = AXIOMS
        .iter()
        .filter(|(kind, _)| *kind == '-')
        .map(|(_, axiom)| *axiom)
        .collect();
    let onto = parse(&axioms);
    assert_eq!(derived(BOTH, &onto), (vec![], vec![], vec![]));
}

/// The passes themselves against the passes with no scan skipped.
#[test]
fn skipping_scans_changes_nothing_on_random_ontologies() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut below = |n: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from((state >> 11) % n as u64).unwrap()
    };
    let (mut class_only, mut value_only, mut unions, mut skipped) = (0, 0, 0, 0);
    for _ in 0..4000 {
        let axioms: Vec<&str> = (0..2 + below(6))
            .map(|_| AXIOMS[below(AXIOMS.len())].1)
            .collect();
        let onto = parse(&axioms);
        let premises = DataPremises::of(&onto);
        let got = derived(premises, &onto);
        assert_eq!(got, derived(BOTH, &onto), "{axioms:#?}");
        let any = usize::from(!got.0.is_empty());
        class_only += any * usize::from(!premises.assertion);
        value_only += any * usize::from(!premises.on_class);
        unions += usize::from(!got.1.is_empty());
        skipped += usize::from(!premises.on_class && !premises.assertion);
    }
    // Each branch is exercised, and with something to lose.
    for n in [class_only, value_only, unions, skipped] {
        assert!(n >= 40, "{class_only} {value_only} {unions} {skipped}");
    }
}
