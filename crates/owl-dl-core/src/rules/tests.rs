#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::io::ofn::writer::AsFunctional;
use horned_owl::model::RcStr;

use super::*;
use crate::convert::convert_ontology;

fn parse(body: &str) -> SetOntology<RcStr> {
    let text = format!(
        "Prefix(:=<http://e/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(swrlb:=<http://www.w3.org/2003/11/swrlb#>)\nOntology(<http://e/o>\n{body}\n)"
    );
    read_ofn(&mut Cursor::new(text), ParserConfiguration::default())
        .expect("parse")
        .0
}

/// `x`, `y`, … in a rule written as `?x`.
fn rule(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(i) = rest.find('?') {
        out.push_str(&rest[..i]);
        let name = &rest[i + 1..=i + 1];
        out.push_str(&format!("Variable(<urn:swrl:var#{name}>)"));
        rest = &rest[i + 2..];
    }
    out + rest
}

fn lowered(body: &str) -> Lowered<RcStr> {
    lower(&parse(&rule(body))).expect("a rule")
}

/// The axioms that stand for rules, without IRIs' namespaces.
fn axioms(l: &Lowered<RcStr>) -> BTreeSet<String> {
    l.origins
        .iter()
        .map(|(c, _)| {
            c.as_functional()
                .to_string()
                .replace("http://e/", "")
                .replace("http://www.w3.org/2002/07/owl#", "owl:")
                .replace("http://www.w3.org/2001/XMLSchema#", "xsd:")
                .replace(RULE_IRI_PREFIX, "#")
                .replace(['<', '>'], "")
        })
        .collect()
}

fn set(xs: &[&str]) -> BTreeSet<String> {
    xs.iter().map(|x| (*x).to_owned()).collect()
}

const TWO: &str = "ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b) ";

#[test]
fn no_rule_is_no_lowering() {
    assert!(lower(&parse(TWO)).is_none());
}

#[test]
fn a_class_rule_is_guarded_by_the_marker_class() {
    let l =
        lowered(&(TWO.to_owned() + "DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))"));
    assert_eq!(
        axioms(&l),
        set(&["SubClassOf(ObjectIntersectionOf(A #named) B)"])
    );
    // The marker holds for the two individuals.
    let marked = l
        .ontology
        .iter()
        .filter(|ac| matches!(&ac.component, C::ClassAssertion(a) if a.ce == CE::Class(Names::<RcStr>::new().named)))
        .count();
    assert_eq!(marked, 2);
    assert_eq!(
        l.summary,
        RuleSummary {
            total: 1,
            applied: 1,
            inert: 0
        }
    );
    assert!(l.beside.is_some());
}

#[test]
fn an_empty_head_is_a_contradiction() {
    let l = lowered(&(TWO.to_owned() + "DLSafeRule(Body(ClassAtom(:A ?x)) Head())"));
    assert_eq!(
        axioms(&l),
        set(&["SubClassOf(ObjectIntersectionOf(A #named) owl:Nothing)"])
    );
}

#[test]
fn an_empty_body_states_the_head_of_every_individual() {
    let l =
        lowered(&(TWO.to_owned() + "DLSafeRule(Body() Head(ClassAtom(:B ?x) ClassAtom(:C :a)))"));
    assert_eq!(
        axioms(&l),
        set(&["SubClassOf(#named B)", "ClassAssertion(C a)"])
    );
}

#[test]
fn a_role_head_grounds_one_side_only() {
    let l = lowered(
        &(TWO.to_owned()
            + "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?x ?y)))"),
    );
    // Two individuals for `?y`, one axiom each, `?y` inside the nominal.
    let got = axioms(&l);
    assert!(
        got.iter()
            .any(|a| a.contains("ObjectSomeValuesFrom(s ObjectOneOf(a))")),
        "{got:?}"
    );
    assert!(
        got.iter()
            .any(|a| a.contains("ObjectSomeValuesFrom(s ObjectOneOf(b))")),
        "{got:?}"
    );
    assert_eq!(l.summary.applied, 1);
}

/// Uberon's rules: without role assertions, nominals or constants every variable can be the
/// same individual, and the rule says `… ∧ r(x,x) → r(x,x)`.
#[test]
fn rules_over_unconnected_individuals_are_inert_when_they_collapse_to_tautologies() {
    let uberon = "DLSafeRule(Body(ObjectPropertyAtom(:p ?x ?y) ObjectPropertyAtom(:r ?y ?z)) \
                  Head(ObjectPropertyAtom(:r ?x ?z)))";
    let typed = "ClassAssertion(:A :a) ClassAssertion(:B :b) ";
    let l = lowered(&(typed.to_owned() + uberon));
    assert_eq!(
        l.summary,
        RuleSummary {
            total: 1,
            applied: 0,
            inert: 1
        }
    );
    assert!(l.origins.is_empty() && l.dropped.is_empty() && l.beside.is_none());
    // Each thing that can connect two individuals, or tell one, switches the argument off.
    for extra in [
        "ObjectPropertyAssertion(:q :a :b)",
        "SubClassOf(:A ObjectHasValue(:p :b))",
        "SubClassOf(:A ObjectOneOf(:b))",
        "HasKey(:A (:p) ())",
        "SubObjectPropertyOf(owl:topObjectProperty :p)",
        "DLSafeRule(Body() Head(SameIndividualAtom(?x ?y)))",
        "DLSafeRule(Body(ClassAtom(:A ?x) ClassAtom(:B ?y)) Head(ObjectPropertyAtom(:p ?x ?y)))",
        "DLSafeRule(Body(ClassAtom(:A ?x)) Head(ObjectPropertyAtom(:p ?x :b)))",
    ] {
        let l = lowered(&format!("{typed}{uberon} {extra}"));
        assert_eq!(l.summary.applied, l.summary.total, "{extra}");
    }
    // Collapsing is not dropping: what is left when `x = y` stays.
    let l = lowered(
        &(typed.to_owned()
            + "DLSafeRule(Body(ObjectPropertyAtom(:p ?x ?y)) Head(ObjectPropertyAtom(:q ?y ?x)))"),
    );
    assert_eq!(l.summary.applied, 1);
}

#[test]
fn without_a_named_individual_a_rule_with_variables_is_inert() {
    let l = lowered("SubClassOf(:A :B) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:C ?x)))");
    assert_eq!(
        l.summary,
        RuleSummary {
            total: 1,
            applied: 0,
            inert: 1
        }
    );
    // An anonymous individual is none.
    let l =
        lowered("ClassAssertion(:A _:n) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:C ?x)))");
    assert_eq!(l.summary.inert, 1);
    // A declared one is.
    let l = lowered(
        "Declaration(NamedIndividual(:a)) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:C ?x)))",
    );
    assert_eq!(l.summary.applied, 1);
    // A rule without atoms contradicts itself, individuals or not.
    let l = lowered("SubClassOf(:A :B) DLSafeRule(Body() Head())");
    assert_eq!(axioms(&l), set(&["SubClassOf(owl:Thing owl:Nothing)"]));
}

#[test]
fn a_rule_is_dropped_whole_with_its_reason() {
    let ok = "ClassAtom(:A ?x)";
    for (body, head, why) in [
        (
            "ClassAtom(:A ?x) BuiltInAtom(swrlb:add ?v ?w)",
            "ClassAtom(:B ?x)",
            "Rule: SWRL built-in atom",
        ),
        (
            "DataPropertyAtom(:d ?x ?v) DataPropertyAtom(:e ?x ?v)",
            "ClassAtom(:B ?x)",
            DATA_VARIABLE,
        ),
        (
            "DataPropertyAtom(:d ?x ?v)",
            "DataPropertyAtom(:e ?x ?v)",
            DATA_VARIABLE,
        ),
        (
            "ClassAtom(:A ?x) DataRangeAtom(xsd:integer ?v)",
            "ClassAtom(:B ?x)",
            DATA_VARIABLE,
        ),
        (
            "ClassAtom(:A ?x) DataRangeAtom(xsd:integer \"1\"^^xsd:integer)",
            "ClassAtom(:B ?x)",
            "Rule: SWRL data range atom on a literal",
        ),
        (
            "DataPropertyAtom(:d ?x ?v)",
            "ClassAtom(:B ?x) DataRangeAtom(xsd:integer ?v)",
            "Rule: SWRL data range atom in the head",
        ),
    ] {
        let l = lowered(&format!("{TWO} DLSafeRule(Body({body}) Head({head}))"));
        assert_eq!(l.dropped, [why], "{body} -> {head}");
        assert!(l.origins.is_empty(), "half applied: {body} -> {head}");
        // The next rule is applied all the same.
        let l = lowered(&format!(
            "{TWO} DLSafeRule(Body({body}) Head({head})) DLSafeRule(Body({ok}) Head(ClassAtom(:C ?x)))"
        ));
        assert_eq!((l.summary.applied, l.dropped.len()), (1, 1));
    }
}

#[test]
fn a_data_variable_of_one_atom_is_an_existential() {
    let l = lowered(
        &(TWO.to_owned()
            + "DLSafeRule(Body(DataPropertyAtom(:d ?x ?v) DataRangeAtom(xsd:integer ?v)) \
               Head(DataPropertyAtom(:e ?x \"1\"^^xsd:integer)))"),
    );
    let got = axioms(&l);
    assert_eq!(got.len(), 1);
    let a = got.first().unwrap();
    assert!(a.contains("DataSomeValuesFrom(d xsd:integer)"), "{a}");
    assert!(a.contains("DataHasValue(e "), "{a}");
}

#[test]
fn conversion_reports_what_the_lowering_did() {
    let src = parse(&rule(
        "ClassAssertion(:A :a) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x))) \
         DLSafeRule(Body(BuiltInAtom(swrlb:add ?v)) Head(ClassAtom(:B :a)))",
    ));
    let o = convert_ontology(&src).unwrap();
    assert_eq!(
        o.rules,
        RuleSummary {
            total: 2,
            applied: 1,
            inert: 0
        }
    );
    assert_eq!(o.dropped.total(), 1);
    let plain = o
        .beside_rules
        .as_ref()
        .expect("no nominal, no universal role");
    assert_eq!(plain.dropped, o.dropped);
    assert!(plain.vocabulary.classes().all(|(_, c)| !is_rule_iri(c)));
    // An id means the same in both.
    for (id, iri) in plain.vocabulary.classes() {
        assert_eq!(o.vocabulary.class_id(iri), Some(id));
    }
    // A rule's class is a class of the ontology whichever conversion is asked.
    assert!(plain.vocabulary.class_id("http://e/B").is_some());
    // A nominal in the TBox lets a rule reach the classes.
    let src = parse(&rule(
        "ClassAssertion(:A :a) SubClassOf(:C ObjectOneOf(:a)) \
         DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))",
    ));
    assert!(convert_ontology(&src).unwrap().beside_rules.is_none());
}

#[test]
fn an_axiom_of_a_rule_cites_the_rule() {
    let src = parse(&rule(
        "ClassAssertion(:A :a) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))",
    ));
    let o = convert_ontology(&src).unwrap();
    let cited = crate::provenance::literal_sources(&src, &o);
    assert!(
        o.axioms
            .iter()
            .filter_map(|ax| cited.get(ax))
            .any(|ac| matches!(ac.component, C::Rule(_)))
    );
}
