//! #765: a blocked sibling may never generate the predecessor that would
//! force it into the self class. Exercise the default classifier directly.
#![allow(clippy::unwrap_used)]

use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn unsat(body: &str) -> Vec<String> {
    let source = format!(
        "Prefix(:=<http://ex.org/>)\nOntology(
        Declaration(Class(:A)) Declaration(Class(:B))
        Declaration(Class(:D)) Declaration(Class(:E))
        Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:ri))
        Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q))
        {body})"
    );
    unsat_source(&source)
}

fn unsat_source(source: &str) -> Vec<String> {
    let (ontology, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .unwrap();
    let result = owl_dl_reasoner::classify(&ontology).unwrap();
    assert!(!result.stats().inconsistent);
    let mut names: Vec<_> = result
        .unsatisfiable_classes()
        .into_iter()
        .map(|iri| iri.strip_prefix("http://ex.org/").unwrap().to_owned())
        .collect();
    names.sort();
    names
}

const W0760: &str = "
    InverseObjectProperties(:r :ri)
    FunctionalObjectProperty(:r)
    SubClassOf(:B ObjectSomeValuesFrom(:ri :D))
    SubClassOf(:D ObjectHasSelf(:r))
    SubClassOf(:E ObjectMinCardinality(2 :ri :B))";

#[test]
fn distinct_self_predecessors_cannot_share_a_target() {
    // Every B is a D and can only point to itself via r.
    assert_eq!(unsat(W0760), ["E"]);
}

const W0724: &str = "
    InverseObjectProperties(:r :ri)
    FunctionalObjectProperty(:r)
    SubClassOf(:A ObjectSomeValuesFrom(:s :B))
    SubClassOf(:A ObjectHasSelf(:r))
    SubClassOf(:B ObjectMinCardinality(2 :q :E))
    SubClassOf(:B ObjectMaxCardinality(1 :q :A))
    SubClassOf(:E ObjectSomeValuesFrom(:ri :A))";

#[test]
fn forced_filler_type_exceeds_qualified_maximum() {
    // w0724: E implies A, so B has incompatible bounds. A requires B.
    let body = W0724;
    assert_eq!(unsat(body), ["A", "B", "E"]);
    assert!(unsat(&body.replace("FunctionalObjectProperty(:r)", "")).is_empty());
}

// #765: HermiT confirms all 16 combinations and their single-witness controls.
#[test]
fn w0724_rewrites_preserve_the_qualified_maximum_clash() {
    let rewrites = [
        (
            "told loop",
            "SubClassOf(:A ObjectHasSelf(:r))",
            "Declaration(Class(:F)) SubClassOf(:A :F) SubClassOf(:F ObjectHasSelf(:r))",
        ),
        ("sub-role loop", "ObjectHasSelf(:r)", "ObjectHasSelf(:t)"),
        (
            "global maximum",
            "FunctionalObjectProperty(:r)",
            "SubClassOf(owl:Thing ObjectMaxCardinality(1 :r))",
        ),
        (
            "minimum one",
            "ObjectSomeValuesFrom(",
            "ObjectMinCardinality(1 ",
        ),
    ];
    let mut failures = Vec::new();
    for mask in 0..(1 << rewrites.len()) {
        let mut body = W0724.to_owned();
        let mut applied = Vec::new();
        for (index, (name, from, to)) in rewrites.iter().enumerate() {
            if mask & (1 << index) != 0 {
                assert!(body.contains(from));
                body = body.replace(from, to);
                applied.push(name);
            }
        }
        if body.contains("ObjectHasSelf(:t)") {
            body.push_str(" Declaration(ObjectProperty(:t)) SubObjectPropertyOf(:t :r)");
        }
        let got = unsat(&body);
        if got != ["A", "B", "E"] {
            failures.push(format!("mask {mask} {applied:?}: {got:?}"));
        }
        let single = body.replace(
            "ObjectMinCardinality(2 :q :E)",
            "ObjectMinCardinality(1 :q :E)",
        );
        let got = unsat(&single);
        if !got.is_empty() {
            failures.push(format!("control {mask} {applied:?}: {got:?}"));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn no_forced_identity_without_the_matching_self_loop() {
    for replacement in ["ObjectHasSelf(:s)", "ObjectUnionOf(ObjectHasSelf(:r) :A)"] {
        assert!(unsat(&W0760.replace("ObjectHasSelf(:r)", replacement)).is_empty());
    }
}

#[test]
fn functionality_must_have_the_right_direction() {
    // A functional outgoing edge to a self-looping D does not imply D.
    let body = "
        FunctionalObjectProperty(:r)
        SubClassOf(:D ObjectHasSelf(:r))
        SubClassOf(:B ObjectSomeValuesFrom(:r :D))
        DisjointClasses(:B :D)";
    assert!(unsat(body).is_empty());
    let inverse = body.replace(
        "FunctionalObjectProperty",
        "InverseFunctionalObjectProperty",
    );
    assert_eq!(unsat(&inverse), ["B"]);
}

#[test]
fn a_folded_sibling_cannot_hide_a_second_forced_merge() {
    for body in [
        // Keep exercising the actual sibling guard. The two-premise
        // antecedent is outside the clausifier's unary implication rule.
        W0760.replace(
            "SubClassOf(:D ObjectHasSelf(:r))",
            "SubClassOf(:D :A) SubClassOf(:D :E2)
             Declaration(Class(:E2))
             SubClassOf(ObjectIntersectionOf(:A :E2) ObjectHasSelf(:r))",
        ),
        W0760.replace(
            "SubClassOf(:D ObjectHasSelf",
            "Declaration(Class(:F)) SubClassOf(:D :F) SubClassOf(:F ObjectHasSelf",
        ),
        W0760.replace(
            "SubClassOf(:D ObjectHasSelf(:r))",
            "SubObjectPropertyOf(:s :r) SubClassOf(:D ObjectHasSelf(:s))",
        ),
        W0760.replace(
            "FunctionalObjectProperty(:r)",
            "SubClassOf(owl:Thing ObjectMaxCardinality(1 :r))",
        ),
        W0760.replace(
            "ObjectSomeValuesFrom(:ri :D)",
            "ObjectMinCardinality(1 :ri :D)",
        ),
    ] {
        assert_eq!(unsat(&body), ["E"], "{body}");
        let single = body.replace(
            "ObjectMinCardinality(2 :ri :B)",
            "ObjectMinCardinality(1 :ri :B)",
        );
        assert!(unsat(&single).is_empty(), "{single}");
    }
}

#[test]
fn scoped_bounds_and_reversed_implications_do_not_force_identity() {
    // All four controls admit an E outside A with an A predecessor.
    for (from, to) in [
        (
            "FunctionalObjectProperty(:r)",
            "SubClassOf(:D ObjectMaxCardinality(1 :r))",
        ),
        (
            "FunctionalObjectProperty(:r)",
            "SubClassOf(owl:Thing ObjectMaxCardinality(1 :r :D))",
        ),
        (
            "SubClassOf(:A ObjectHasSelf(:r))",
            "SubClassOf(:D :A) SubClassOf(:D ObjectHasSelf(:r))",
        ),
        (
            "ObjectHasSelf(:r))",
            "ObjectHasSelf(:s)) SubObjectPropertyOf(:r :s)",
        ),
    ] {
        let control = W0724.replace(from, to);
        assert!(unsat(&control).is_empty(), "{control}");
    }
}

#[test]
fn scoped_maximum_and_domain_premise_must_hold_at_the_loop_node() {
    // #804 review p6 and n18 (both positive). Preserve the declarations
    // and order from the original files, which differ only in the maximum.
    let p6 = "Prefix(:=<http://ex.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:ri)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q))
Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:u))
InverseObjectProperties(:r :ri)
SubClassOf(:A ObjectMaxCardinality(1 :r))
SubClassOf(:A ObjectSomeValuesFrom(:s :B))
SubClassOf(:A ObjectHasSelf(:r))
SubClassOf(:B ObjectMinCardinality(2 :q :E))
SubClassOf(:B ObjectMaxCardinality(1 :q :A))
SubClassOf(:E ObjectSomeValuesFrom(:ri :A))
)
";
    let n18 = p6.replace(
        "SubClassOf(:A ObjectMaxCardinality",
        "ObjectPropertyDomain(:s ObjectMaxCardinality",
    );
    let mut failures = Vec::new();
    for (name, source) in [("p6", p6), ("n18", n18.as_str())] {
        let got = unsat_source(source);
        if got != ["A", "B", "E"] {
            failures.push((name, got));
        }
    }
    // An incoming s edge or a vacuous lower bound does not establish
    // membership in the domain of s. A bound on D ⊑ A need not hold on A.
    let edge = "ObjectSomeValuesFrom(:s :B)";
    for (name, source) in [
        (
            "incoming s edge",
            n18.replace(edge, "ObjectSomeValuesFrom(ObjectInverseOf(:s) :B)"),
        ),
        (
            "maximum on subclass",
            p6.replace(
                "SubClassOf(:A ObjectMaxCardinality(1 :r))",
                "SubClassOf(:D :A) SubClassOf(:D ObjectMaxCardinality(1 :r))",
            ),
        ),
        (
            "zero minimum",
            n18.replace(edge, "ObjectMinCardinality(0 :s :B)"),
        ),
    ] {
        let got = unsat_source(&source);
        if !got.is_empty() {
            failures.push((name, got));
        }
    }
    for (scope, clash) in [
        ("SubClassOf(:A ObjectMaxCardinality(1 :r))", true),
        ("ObjectPropertyDomain(:s ObjectMaxCardinality(1 :r))", true),
        ("SubClassOf(:E ObjectMaxCardinality(1 :r))", false),
        ("ObjectPropertyDomain(:q ObjectMaxCardinality(1 :r))", false),
        ("ObjectPropertyRange(:s ObjectMaxCardinality(1 :r))", false),
        ("SubClassOf(:A ObjectMaxCardinality(1 :r :A))", false),
        ("SubClassOf(:A ObjectMaxCardinality(2 :r))", false),
        (
            "SubClassOf(:A ObjectUnionOf(:D ObjectMaxCardinality(1 :r)))",
            false,
        ),
        (
            "SubClassOf(ObjectIntersectionOf(:A :D) ObjectMaxCardinality(1 :r))",
            false,
        ),
    ] {
        let body = W0724.replace("FunctionalObjectProperty(:r)", scope);
        let got = unsat(&body);
        if (clash && got != ["A", "B", "E"]) || (!clash && !got.is_empty()) {
            failures.push((scope, got));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn positive_minimum_supplies_a_predecessor_but_zero_does_not() {
    let source = W0724.replace(
        "FunctionalObjectProperty(:r)",
        "SubClassOf(:A ObjectMaxCardinality(1 :r))",
    );
    for (n, expected) in [
        (0, vec![]),
        (1, vec!["A", "B", "E"]),
        (2, vec!["A", "B", "E"]),
    ] {
        let body = source.replace(
            "ObjectSomeValuesFrom(:ri :A)",
            &format!("ObjectMinCardinality({n} :ri :A)"),
        );
        assert_eq!(unsat(&body), expected, "{n}");
    }
}

/// #765: prove both successor edges and their common maximum at the witness.
/// Each control weakens or reverses just the premise under test.
#[test]
fn witness_scope_and_edge_rewrites() {
    let base = W0724.replace(
        "FunctionalObjectProperty(:r)",
        "Declaration(ObjectProperty(:t))",
    );
    let domain = "ObjectPropertyDomain(:s ObjectMaxCardinality(1 :r))";
    let max = "SubClassOf(:A ObjectMaxCardinality(1 :r))";
    let edge = "SubClassOf(:A ObjectSomeValuesFrom(:s :B))";
    let inverse = "ObjectPropertyRange(ObjectInverseOf(:s) ObjectMaxCardinality(1 :r))";
    let mut failures = Vec::new();
    for (name, bound, from, to, clash) in [
        (
            "superclass",
            "SubClassOf(:D ObjectMaxCardinality(1 :r))",
            "",
            "SubClassOf(:A :D)",
            true,
        ),
        (
            "subclass",
            "SubClassOf(:D ObjectMaxCardinality(1 :r))",
            "",
            "SubClassOf(:D :A)",
            false,
        ),
        (
            "super-role",
            "SubClassOf(:A ObjectMaxCardinality(1 :t))",
            "",
            "SubObjectPropertyOf(:r :t)",
            true,
        ),
        (
            "sub-role",
            "SubClassOf(:A ObjectMaxCardinality(1 :t))",
            "",
            "SubObjectPropertyOf(:t :r)",
            false,
        ),
        (
            "inverse maximum",
            "SubClassOf(:A ObjectMaxCardinality(1 :t))",
            "",
            "SubObjectPropertyOf(ObjectInverseOf(:r) :t)",
            false,
        ),
        (
            "conjunctive filler",
            max,
            ":ri :A",
            ":ri ObjectIntersectionOf(:A :D)",
            true,
        ),
        (
            "disjunctive filler",
            max,
            ":ri :A",
            ":ri ObjectUnionOf(:A :D)",
            false,
        ),
        (
            "typed return",
            max,
            "ObjectHasSelf(:r)",
            "ObjectSomeValuesFrom(:r :A)",
            true,
        ),
        (
            "wrong return",
            max,
            "ObjectHasSelf(:r)",
            "ObjectSomeValuesFrom(:r :D)",
            false,
        ),
        ("inverse range", inverse, "", "", true),
        (
            "inverse range minimum",
            inverse,
            "ObjectSomeValuesFrom(:s :B)",
            "ObjectMinCardinality(1 :s :B)",
            true,
        ),
        (
            "wrong range",
            inverse,
            "ObjectSomeValuesFrom(:s :B)",
            "ObjectSomeValuesFrom(ObjectInverseOf(:s) :B)",
            false,
        ),
        (
            "qualified domain",
            "SubClassOf(ObjectSomeValuesFrom(:s :B) ObjectMaxCardinality(1 :r))",
            "",
            "",
            true,
        ),
        (
            "wrong qualifier",
            "SubClassOf(ObjectSomeValuesFrom(:s :D) ObjectMaxCardinality(1 :r))",
            "",
            "",
            false,
        ),
        (
            "edge inclusion",
            "ObjectPropertyDomain(:t ObjectMaxCardinality(1 :r))",
            "",
            "SubObjectPropertyOf(:s :t)",
            true,
        ),
        (
            "reversed inclusion",
            "ObjectPropertyDomain(:t ObjectMaxCardinality(1 :r))",
            "",
            "SubObjectPropertyOf(:t :s)",
            false,
        ),
        (
            "inherited edge",
            domain,
            edge,
            "SubClassOf(:A :D) SubClassOf(:D ObjectSomeValuesFrom(:s :B))",
            true,
        ),
        (
            "non-inherited edge",
            domain,
            edge,
            "SubClassOf(:D :A) SubClassOf(:D ObjectSomeValuesFrom(:s :B))",
            false,
        ),
        (
            "loop domain",
            "ObjectPropertyDomain(:r ObjectMaxCardinality(1 :r))",
            "",
            "",
            true,
        ),
        (
            "loop range",
            "ObjectPropertyRange(:r ObjectMaxCardinality(1 :r))",
            "",
            "",
            true,
        ),
        (
            "inverse loop domain",
            "ObjectPropertyDomain(:ri ObjectMaxCardinality(1 :r))",
            "",
            "",
            true,
        ),
        (
            "inverse loop range",
            "ObjectPropertyRange(:ri ObjectMaxCardinality(1 :r))",
            "",
            "",
            true,
        ),
        (
            "loop super-role",
            "ObjectPropertyDomain(:t ObjectMaxCardinality(1 :r))",
            "",
            "SubObjectPropertyOf(:r :t)",
            true,
        ),
        (
            "loop inverse super-role",
            "ObjectPropertyRange(:t ObjectMaxCardinality(1 :r))",
            "",
            "SubObjectPropertyOf(:ri :t)",
            true,
        ),
    ] {
        let body = if from.is_empty() {
            format!("{base} {to}")
        } else {
            assert!(base.contains(from));
            base.replace(from, to)
        };
        let got = unsat(&format!("{body} {bound}"));
        // D also requires a successor in the empty class B in this case.
        let expected: &[&str] = match (name, clash) {
            ("inherited edge", _) => &["A", "B", "D", "E"],
            (_, true) => &["A", "B", "E"],
            (_, false) => &[],
        };
        if got != expected {
            failures.push((name, got));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

fn scoped_w0724(bound: &str) -> String {
    W0724.replace("FunctionalObjectProperty(:r)", bound)
}

#[test]
fn inherited_bound_cannot_cross_a_shared_superclass() {
    // A and D can share a superclass without A inheriting D's bound.
    let body = scoped_w0724(
        "Declaration(Class(:C)) SubClassOf(:A :C) SubClassOf(:D :C)
         SubClassOf(:D ObjectMaxCardinality(1 :r))",
    );
    assert!(unsat(&body).is_empty());
}

#[test]
fn typed_return_requires_the_directed_role_and_the_witness_type() {
    // An unrelated loop keeps the return prefilter open even for the wrong filler.
    let base =
        scoped_w0724("SubClassOf(:A ObjectMaxCardinality(1 :r)) SubClassOf(:D ObjectHasSelf(:s))");
    for edge in [
        "ObjectSomeValuesFrom(:ri :A)",
        "ObjectSomeValuesFrom(:s :A)",
        "ObjectSomeValuesFrom(:r :D)",
    ] {
        let body = base.replace("ObjectHasSelf(:r)", edge);
        assert!(unsat(&body).is_empty(), "{edge}");
    }
}

#[test]
fn qualified_domain_requires_one_edge_with_both_premises() {
    // A has s.B and t.D. Neither edge proves s.D, even though A has both.
    let body = scoped_w0724(
        "Declaration(ObjectProperty(:t))
         SubClassOf(:A ObjectSomeValuesFrom(:t :D))
         SubClassOf(ObjectSomeValuesFrom(:s :D) ObjectMaxCardinality(1 :r))",
    );
    assert!(unsat(&body).is_empty());
}

#[test]
fn inherited_edge_must_entail_the_directed_domain_role() {
    let base = scoped_w0724(
        "Declaration(ObjectProperty(:t)) SubClassOf(:A :D)
         ObjectPropertyDomain(:t ObjectMaxCardinality(1 :r))",
    )
    .replace(
        "SubClassOf(:A ObjectSomeValuesFrom(:s :B))",
        "SubClassOf(:D ObjectSomeValuesFrom(:s :B))",
    );
    for inclusion in [
        "SubObjectPropertyOf(:t :s)",
        "SubObjectPropertyOf(ObjectInverseOf(:s) :t)",
    ] {
        assert!(
            unsat(&format!("{base} {inclusion}")).is_empty(),
            "{inclusion}"
        );
    }
}

#[test]
fn return_and_bound_must_match_the_generating_edge() {
    // The global candidate set contains r via D. At A only s is bounded.
    let body = scoped_w0724(
        "SubClassOf(:D ObjectMaxCardinality(1 :r))
         SubClassOf(:A ObjectMaxCardinality(1 :s))",
    )
    .replace("ObjectHasSelf(:r)", "ObjectHasSelf(:s)");
    assert!(unsat(&body).is_empty());
}

#[test]
fn self_edge_does_not_discharge_an_unrelated_qualifier() {
    let body = scoped_w0724("SubClassOf(ObjectSomeValuesFrom(:r :D) ObjectMaxCardinality(1 :r))");
    assert!(unsat(&body).is_empty());
}

#[test]
fn domain_maximum_must_be_unqualified_and_one() {
    for bound in ["2 :r", "1 :r :A"] {
        let body = scoped_w0724(&format!(
            "ObjectPropertyDomain(:s ObjectMaxCardinality({bound}))"
        ));
        assert!(unsat(&body).is_empty(), "{bound}");
    }
}

#[test]
fn qualified_domain_maximum_must_be_unqualified_and_one() {
    for bound in ["2 :r", "1 :r :A"] {
        let body = scoped_w0724(&format!(
            "SubClassOf(ObjectSomeValuesFrom(:s :B) ObjectMaxCardinality({bound}))"
        ));
        assert!(unsat(&body).is_empty(), "{bound}");
    }
}

#[test]
fn return_to_a_strict_superclass_does_not_force_the_witness_type() {
    let body = scoped_w0724(
        "SubClassOf(:A :D) SubClassOf(:A ObjectMaxCardinality(1 :r))
         SubClassOf(:B ObjectHasSelf(:s))",
    )
    .replace("ObjectHasSelf(:r)", "ObjectSomeValuesFrom(:r :D)");
    assert!(unsat(&body).is_empty());
}

#[test]
fn inherited_typed_return_needs_no_unrelated_loop() {
    let body = scoped_w0724("SubClassOf(:A :D) SubClassOf(:A ObjectMaxCardinality(1 :r))").replace(
        "SubClassOf(:A ObjectHasSelf(:r))",
        "SubClassOf(:D ObjectSomeValuesFrom(:r :A))",
    );
    assert_eq!(unsat(&body), ["A", "B", "D", "E"]);
}
