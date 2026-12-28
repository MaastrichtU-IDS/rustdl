#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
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
        let _ = write!(out, "Variable(<urn:swrl:var#{name}>)");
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
    // `?y` is grounded, inside a nominal; only `b` has an incoming `r`.
    let nominals = |l: &Lowered<RcStr>| {
        axioms(l)
            .iter()
            .filter(|a| a.contains("ObjectSomeValuesFrom(s "))
            .count()
    };
    let got = axioms(&l);
    assert!(
        got.iter()
            .any(|a| a.contains("ObjectSomeValuesFrom(s ObjectOneOf(b))")),
        "{got:?}"
    );
    assert_eq!(nominals(&l), 1, "{got:?}");
    // For a caller that will equate individuals, all of them.
    let all = keep_all_instances();
    let l = lowered(
        &(TWO.to_owned()
            + "DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?x ?y)))"),
    );
    drop(all);
    assert_eq!(nominals(&l), 2);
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
    let rule = |body: &str, head: &str| format!("DLSafeRule(Body({body}) Head({head}))");
    for (extra, applied) in [
        (
            "ObjectPropertyAssertion(:p :a :b) ObjectPropertyAssertion(:r :b :a)",
            1,
        ),
        // Connected, but not by what the rule asks for.
        (
            "ObjectPropertyAssertion(:p :a :b) ObjectPropertyAssertion(:r :a :b)",
            0,
        ),
        ("SubClassOf(:A ObjectHasValue(:p :b))", 1),
        ("SubClassOf(:A ObjectOneOf(:b))", 1),
        ("HasKey(:A (:p) ())", 1),
        ("SubObjectPropertyOf(owl:topObjectProperty :p)", 1),
        ("SubObjectPropertyOf(:p owl:topObjectProperty)", 0),
    ] {
        let l = lowered(&format!("{typed}{uberon} {extra}"));
        assert_eq!(l.summary.applied, applied, "{extra}");
    }
    for (first, second) in [
        (
            rule(
                "ClassAtom(:A ?x) ClassAtom(:B ?y)",
                "ObjectPropertyAtom(:p ?x ?y)",
            ),
            rule(
                "ClassAtom(:A ?x) ClassAtom(:B ?y)",
                "ObjectPropertyAtom(:r ?y ?x)",
            ),
        ),
        (
            rule("ClassAtom(:A ?x)", "ObjectPropertyAtom(:p ?x :b)"),
            rule("ClassAtom(:A ?x)", "ObjectPropertyAtom(:r :b ?x)"),
        ),
    ] {
        let l = lowered(&format!("{typed}{uberon} {first} {second}"));
        assert_eq!(l.summary.applied, 3, "{first} {second}");
    }
    // Collapsing is not dropping: what is left when `x = y` stays.
    let l = lowered(&format!(
        "{typed} ReflexiveObjectProperty(:p) {}",
        rule(
            "ObjectPropertyAtom(:p ?x ?y)",
            "ObjectPropertyAtom(:q ?y ?x)"
        )
    ));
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
        "ClassAssertion(:A :a) ClassAssertion(:Z :a) \
         DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x))) \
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
    let plain = o.beside_rules().expect("no nominal, no universal role");
    assert_eq!(plain.dropped, o.dropped);
    assert!(plain.vocabulary.classes().all(|(_, c)| !is_rule_iri(c)));
    // An id means the same in both.
    for (id, iri) in plain.vocabulary.classes() {
        assert_eq!(o.vocabulary.class_id(iri), Some(id));
    }
    // A rule's class is a class of the ontology whichever conversion is asked.
    assert!(plain.vocabulary.class_id("http://e/B").is_some());
    // A nominal or the universal role in the TBox lets a rule reach the classes.
    for link in [
        "ObjectOneOf(:a)",
        "ObjectAllValuesFrom(owl:topObjectProperty ObjectComplementOf(:B))",
    ] {
        let src = parse(&rule(&format!(
            "ClassAssertion(:A :a) SubClassOf(:C {link}) \
             DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))"
        )));
        let o = convert_ontology(&src).unwrap();
        assert!(o.beside_rules().is_none(), "{link}");
    }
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

/// Which individuals `?y` is grounded with in `r(?x,?y) → s(?x,?y)`.
fn grounded(extra: &str) -> Vec<&'static str> {
    let l = lowered(&format!(
        "{extra} DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ObjectPropertyAtom(:s ?x ?y)))"
    ));
    let got = axioms(&l);
    ["a", "b", "c", "d"]
        .into_iter()
        .filter(|i| {
            got.iter()
                .any(|a| a.contains(&format!("ObjectSomeValuesFrom(s ObjectOneOf({i}))")))
        })
        .collect()
}

/// Every way an edge between two individuals can come about, each with a control.
#[test]
fn the_instances_written_are_those_some_model_needs() {
    let edge = "Declaration(NamedIndividual(:c)) Declaration(NamedIndividual(:d)) \
                ObjectPropertyAssertion(:q :a :b)";
    let with = |extra: &str| grounded(&format!("{edge} {extra}"));
    assert_eq!(with(""), [""; 0]);
    assert_eq!(with("SubObjectPropertyOf(:q :r)"), ["b"]);
    assert_eq!(with("SubObjectPropertyOf(:r :q)"), [""; 0]);
    assert_eq!(with("EquivalentObjectProperties(:q :r)"), ["b"]);
    assert_eq!(with("InverseObjectProperties(:q :r)"), ["a"]);
    assert_eq!(with("SubObjectPropertyOf(ObjectInverseOf(:q) :r)"), ["a"]);
    assert_eq!(
        with("SubObjectPropertyOf(:q :r) SymmetricObjectProperty(:r)"),
        ["a", "b"]
    );
    // A chain or a transitive role: whatever is connected. That includes an individual with
    // itself (`d`), by way of an unnamed neighbour and back.
    let two = "ObjectPropertyAssertion(:q :b :c)";
    assert_eq!(
        with(&format!(
            "{two} SubObjectPropertyOf(ObjectPropertyChain(:q :q) :r)"
        )),
        ["a", "b", "c", "d"]
    );
    assert_eq!(
        with(&format!(
            "{two} SubObjectPropertyOf(:t :r) TransitiveObjectProperty(:t)"
        )),
        ["a", "b", "c", "d"]
    );
    // A counted role can take over an edge between two individuals.
    assert_eq!(
        with("SubObjectPropertyOf(:q :f) SubObjectPropertyOf(:r :f) FunctionalObjectProperty(:f)"),
        ["a", "b"]
    );
    assert_eq!(
        with(
            "SubObjectPropertyOf(:q :f) SubObjectPropertyOf(:r :f) \
             SubClassOf(:A ObjectMaxCardinality(1 :f))"
        ),
        ["a", "b"]
    );
    // An equality carries an edge over, asserted or by a rule or by counting.
    let r = "ObjectPropertyAssertion(:r :a :b)";
    assert_eq!(with(r), ["b"]);
    assert_eq!(with(&format!("{r} SameIndividual(:b :c)")), ["b", "c"]);
    assert_eq!(
        with(&format!(
            "{r} DLSafeRule(Body() Head(SameIndividualAtom(:b :c)))"
        )),
        ["b", "c"]
    );
    assert_eq!(
        with(&format!(
            "{r} ObjectPropertyAssertion(:g :d :b) ObjectPropertyAssertion(:g :d :c) \
             FunctionalObjectProperty(:g)"
        )),
        ["b", "c"]
    );
    // No variable takes an anonymous individual, unless it is equal to a named one.
    let n = "ObjectPropertyAssertion(:r :a _:n)";
    assert_eq!(with(n), [""; 0]);
    assert_eq!(with(&format!("{n} SameIndividual(:c _:n)")), ["c"]);
    // The head of another rule, or of the same.
    assert_eq!(
        with("DLSafeRule(Body(ObjectPropertyAtom(:q ?x ?y)) Head(ObjectPropertyAtom(:r ?y ?x)))"),
        ["a"]
    );
    // Outside the argument: everything.
    for extra in [
        "ReflexiveObjectProperty(:r)",
        "SubClassOf(:A ObjectHasSelf(:r))",
        "SubClassOf(:A ObjectHasValue(:r :c))",
        "ClassAssertion(ObjectOneOf(:a) :b)",
        "HasKey(:A (:r) ())",
        "TransitiveObjectProperty(:f) FunctionalObjectProperty(:f) SubObjectPropertyOf(:r :f)",
        "DLSafeRule(Body(DifferentIndividualsAtom(:a ?x)) Head(ClassAtom(:A ?x)))",
        "DLSafeRule(Body(SameIndividualAtom(:a :b)) Head(ClassAtom(:A :c)))",
    ] {
        assert_eq!(with(extra), ["a", "b", "c", "d"], "{extra}");
    }
}

/// A cycle through the head's object is cut by grounding that one variable: the rule is linear
/// in the individuals (`ore_ont_8250` wrote 65,348 axioms for one such rule, quadratic).
#[test]
fn a_cycle_through_a_grounded_variable_is_cut_there() {
    let count = |n: usize| {
        let mut names = String::new();
        for i in 0..n {
            let _ = write!(names, "ClassAssertion(ObjectOneOf(:i{i}) :i{i}) ");
        }
        let l = lowered(&format!(
            "{names} DLSafeRule(Body(ObjectPropertyAtom(:p ?x ?y) ObjectPropertyAtom(:q ?y ?z) \
             ObjectPropertyAtom(:r ?x ?w) ObjectPropertyAtom(:s ?w ?z)) \
             Head(ObjectPropertyAtom(:t ?x ?z)))"
        ));
        assert_eq!(l.summary.applied, 1);
        l.origins.len()
    };
    let step = count(5) - count(4);
    assert!(step <= 10, "{step} axioms for one more individual");
    assert_eq!(count(9) - count(5), 4 * step);
}

/// `differentFrom` in a filler is asked of role successors only, and no rule of the lowering is
/// triggered by the class that every individual has if it has another trigger.
#[test]
fn a_rule_does_not_split_on_every_individual() {
    let src = parse(&rule(
        "ClassAssertion(ObjectOneOf(:a) :a) ClassAssertion(:A :b) \
         DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y) ObjectPropertyAtom(:s ?x ?z) \
         DifferentIndividualsAtom(?y ?z)) Head(ClassAtom(:B ?x)))",
    ));
    let mut o = convert_ontology(&src).unwrap();
    let named = o.concepts.common_class.expect("the marker class");
    let axioms = crate::nnf_axioms(&mut o);
    let tbox = crate::absorb(&axioms, &mut o.concepts);
    assert!(tbox.concept_rules.iter().all(|r| r.trigger != named));
    assert!(!tbox.concept_rules.is_empty());
}

/// `C ≡ {a, b}` with `C` used nowhere else says `C(a), C(b)`: the shortcuts stay on (`ro`). Any
/// use of `C` that a smaller `C` could break turns them off; a rule that may meet `a` leaves
/// open only what is above `C`.
#[test]
fn a_listing_of_individuals_is_no_nominal() {
    let convert = |more: &str| {
        let src = parse(&rule(&format!(
            "EquivalentClasses(:C ObjectOneOf(:a :b)) ClassAssertion(:C :a) SubClassOf(:C :D) \
             ObjectPropertyAssertion(:r :x :y) {more} \
             DLSafeRule(Body(ObjectPropertyAtom(:r ?u ?v)) Head(ClassAtom(:B ?v)))"
        )));
        convert_ontology(&src).unwrap()
    };
    assert!(convert("").beside_rules().is_some());
    // As the superclass of a query `:C` occurs negated only.
    assert!(
        convert("EquivalentClasses(<urn:rustdl-ce-probe:q2> :C)")
            .beside_rules()
            .is_some()
    );
    for more in [
        "EquivalentClasses(<urn:rustdl-ce-probe:q> :C)",
        "SubClassOf(:E :C)",
        "SubClassOf(:E ObjectSomeValuesFrom(:r :C))",
        "SubClassOf(ObjectComplementOf(:C) :E)",
        "ClassAssertion(:C :x)",
        "ClassAssertion(ObjectComplementOf(:C) :x)",
        "ObjectPropertyRange(:r :C)",
        "EquivalentClasses(:C ObjectOneOf(:x))",
        "SubClassOf(:E ObjectOneOf(:a))",
        "DLSafeRule(Body(ObjectPropertyAtom(:r ?u ?v)) Head(ClassAtom(:C ?v)))",
    ] {
        assert!(convert(more).beside.is_none(), "{more}");
    }
    for more in [
        "ObjectPropertyAssertion(:r :x :a)",
        "ObjectPropertyAssertion(:s :a :x)",
        "SameIndividual(:a :x)",
        "DLSafeRule(Body(ObjectPropertyAtom(:r ?u ?v)) Head(ObjectPropertyAtom(:s ?u :a)))",
        "SubClassOf(:E ObjectHasSelf(:s)) HasKey(:B () (:d))",
        "SubClassOf(:E ObjectHasSelf(:s)) DLSafeRule(Body(ClassAtom(:B ?u) ClassAtom(:D ?v)) \
         Head(ClassAtom(:E ?v)))",
        "DLSafeRule(Body(ObjectPropertyAtom(:r ?u ?v)) Head(SameIndividualAtom(?u :a)))",
    ] {
        let o = convert(more);
        assert!(o.beside_rules().is_none(), "{more}");
        let id = |c: &str| o.vocabulary.class_id(&format!("http://e/{c}"));
        assert!(o.beside_rules_for(id("C")).is_none(), "{more}");
        assert!(o.beside_rules_for(id("B")).is_some(), "{more}");
        assert!(o.beside_rules_for(None).is_some(), "{more}");
    }
    // Rules that meet the listed individuals, which nothing connects to the others: their
    // instances there are kept, and only those.
    for more in [
        "SubClassOf(:E ObjectHasSelf(:s))",
        "DLSafeRule(Body(ObjectPropertyAtom(:r ?u ?v)) Head(ObjectPropertyAtom(:s ?u ?v)))",
    ] {
        let more = format!("{more} DLSafeRule(Body(ClassAtom(:D ?v)) Head(ClassAtom(:E ?v)))");
        let o = convert(&more);
        let near = o.beside_rules().expect(&more);
        let named = |o: &crate::InternalOntology| {
            let is = |a: &&crate::Axiom| !matches!(a, crate::Axiom::DeclareClass(_));
            o.axioms.iter().filter(is).count()
        };
        assert!(named(near) <= named(&o), "{more}");
        assert!(
            near.vocabulary.classes().any(|(_, c)| is_rule_iri(c)),
            "{more}"
        );
    }
}

/// Every instance of a rule folds, also where grounded variables take one value or that of a
/// constant: every atom pattern over four variables and a constant, every way to coincide.
#[test]
fn coinciding_individuals_never_lose_an_instance() {
    let terms = ["?w", "?x", "?y", "?z", ":a"];
    let mut state = 7u64;
    let mut next = |n: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).unwrap() % n
    };
    for _ in 0..3_000 {
        let atoms: Vec<String> = (0..2 + next(4))
            .map(|_| {
                let (s, o) = (terms[next(5)], terms[next(5)]);
                format!("ObjectPropertyAtom(:{} {s} {o})", ["r", "s"][next(2)])
            })
            .collect();
        let (s, o) = (terms[next(4)], terms[next(5)]);
        // `A(..)` keeps the pruning away: the nominal in the TBox.
        let text = format!(
            "SubClassOf(:A ObjectOneOf(:a)) ClassAssertion(:A :b) \
             DLSafeRule(Body({}) Head(ObjectPropertyAtom(:t {s} {o})))",
            atoms.join(" ")
        );
        let l = lowered(&rule(&text));
        assert!(l.dropped.is_empty(), "{:?}: {text}", l.dropped);
    }
}

/// Should an instance not fold, the whole rule goes, with a reason.
#[test]
fn a_rule_with_an_unwritten_instance_is_dropped_visibly() {
    REFUSE.set(true);
    let l = lowered(&rule(
        "ClassAssertion(:A :a) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))",
    ));
    REFUSE.set(false);
    assert_eq!(
        l.dropped,
        ["Rule: SWRL rule with an instance of no tree form"]
    );
    assert_eq!((l.summary.applied, l.origins.len()), (0, 0));
    assert!(l.beside.is_none());
}

/// Two subjects of an inverse functional role can be one individual, so a rule body can join
/// their edges (`Reach::build`, both ends of a counted role).
#[test]
fn an_inverse_functional_role_joins_the_edges_of_its_subjects() {
    let l = lowered(&rule(
        "InverseFunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :a :c) \
         ObjectPropertyAssertion(:r :b :c) ObjectPropertyAssertion(:s :a :d) \
         ObjectPropertyAssertion(:t :b :e) \
         DLSafeRule(Body(ObjectPropertyAtom(:s ?x ?y) ObjectPropertyAtom(:t ?x ?z)) \
         Head(ObjectPropertyAtom(:u ?y ?z)))",
    ));
    assert_eq!(l.summary.applied, 1, "u(d, e) is entailed");
}
