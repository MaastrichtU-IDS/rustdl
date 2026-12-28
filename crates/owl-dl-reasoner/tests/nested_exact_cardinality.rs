//! Nested `ObjectExactCardinality` costs time and memory about linear in the depth (#900).
//!
//! Conversion stores `= n r.C` as `≥n r.C ⊓ ≤n r.C`, and the pool shares the one `C`. Every
//! pass that walked the expression as a tree went through `C` twice, `2^depth` steps in all:
//! normal form, clausification (which also made `2^depth` clauses), and the scans for
//! nominals, counting, data ranges and signatures.
//!
//! The answers come first: sharing must not lose or invent any. The cost tests then use 60
//! levels, where one unshared walk is `2^60` steps, so nothing here measures time. The sizes
//! themselves are counted in `owl-dl-core` (`normalize`, `ir`, `clause`, `convert`) and, for
//! the depth of 300 that the Functional Syntax reader refuses, below.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::{Build, ClassExpression, MutableOntology, RcStr, SubClassOf};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{
    Classification, cb_fragment_features, classify, classify_saturation_only, is_class_satisfiable,
    is_consistent, is_subclass_of, realize,
};

const DEPTHS: [usize; 3] = [2, 3, 12];

fn iri(name: &str) -> String {
    format!("http://e/{name}")
}

/// `= n r.( … = n r.leaf)`, `depth` levels.
fn nested(n: u32, depth: usize, leaf: &str) -> String {
    (0..depth).fold(leaf.to_owned(), |c, _| {
        format!("ObjectExactCardinality({n} :r {c})")
    })
}

fn onto(axioms: &[String]) -> SetOntology<RcStr> {
    let doc = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(\n\
         Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))\n\
         Declaration(ObjectProperty(:r)) Declaration(DataProperty(:p))\n{}\n)",
        axioms.join("\n")
    );
    read(&mut doc.as_bytes(), ParserConfiguration::default())
        .unwrap()
        .0
}

fn sub(c: &str, d: &str) -> String {
    format!("SubClassOf({c} {d})")
}

fn unsat(c: &Classification) -> Vec<String> {
    let mut v: Vec<String> = c
        .unsatisfiable_classes()
        .into_iter()
        .map(|s| s.rsplit('/').next().unwrap().to_owned())
        .collect();
    v.sort();
    v
}

/// `A ⊑ E`, `E ⊑ D` for a nested `E`: `E` is needed as itself and negated.
#[test]
fn a_subsumption_through_nested_exact_cardinalities_is_found() {
    for depth in DEPTHS {
        let e = nested(2, depth, ":B");
        let o = onto(&[sub(":A", &e), sub(&e, ":D")]);
        assert!(is_subclass_of(&o, &iri("A"), &iri("D")).unwrap(), "{depth}");
    }
}

/// `= 2 r.F` and `= 1 r.F` for the same nested `F`: the `≥` of one against the `≤` of the
/// other, which needs the filler in both polarities.
#[test]
fn two_counts_of_the_same_nested_filler_clash() {
    for depth in DEPTHS {
        let filler = nested(2, depth - 1, ":B");
        let o = onto(&[
            sub(":A", &format!("ObjectExactCardinality(2 :r {filler})")),
            sub(":A", &format!("ObjectExactCardinality(1 :r {filler})")),
        ]);
        assert!(!is_class_satisfiable(&o, &iri("A")).unwrap(), "{depth}");
        assert!(is_consistent(&o).unwrap(), "{depth}");
    }
    let filler = nested(2, 1, ":B");
    let o = onto(&[
        sub(":A", &format!("ObjectExactCardinality(2 :r {filler})")),
        sub(":A", &format!("ObjectExactCardinality(1 :r {filler})")),
    ]);
    assert_eq!(unsat(&classify(&o).unwrap()), ["A"]);
}

/// The innermost class is empty: `classify` carries that to the outside.
#[test]
fn an_empty_leaf_empties_the_class_outside() {
    for depth in DEPTHS {
        let o = onto(&[sub(":B", "owl:Nothing"), sub(":A", &nested(2, depth, ":B"))]);
        assert_eq!(unsat(&classify(&o).unwrap()), ["A", "B"], "{depth}");
        assert!(!is_class_satisfiable(&o, &iri("A")).unwrap(), "{depth}");
    }
}

/// Negatives: nothing follows from the nesting alone, nor from a filler that only looks
/// alike (another number, or a larger class, in the innermost place).
#[test]
fn nothing_is_derived_that_does_not_follow() {
    for depth in DEPTHS.into_iter().chain([30]) {
        let o = onto(&[sub(":A", &nested(2, depth, ":B"))]);
        let c = classify(&o).unwrap();
        assert!(unsat(&c).is_empty(), "{depth}");
        assert!(!c.is_subclass(&iri("A"), &iri("B")), "{depth}");
        assert!(is_class_satisfiable(&o, &iri("A")).unwrap(), "{depth}");
        assert!(
            !is_subclass_of(&o, &iri("A"), &iri("B")).unwrap(),
            "{depth}"
        );
    }
    for depth in [2, 3] {
        let outside = |inner: &str| nested(2, depth - 1, inner);
        let have = sub(":A", &outside("ObjectExactCardinality(2 :r :B)"));
        for other in [
            "ObjectExactCardinality(3 :r :B)",
            "ObjectExactCardinality(2 :r :D)",
        ] {
            let o = onto(&[
                have.clone(),
                sub(":B", ":D"),
                sub(&outside(other), ":Z"),
                "Declaration(Class(:Z))".to_owned(),
            ]);
            assert!(
                !is_subclass_of(&o, &iri("A"), &iri("Z")).unwrap(),
                "{depth}, {other}"
            );
            assert!(is_class_satisfiable(&o, &iri("A")).unwrap(), "{depth}");
        }
    }
}

/// 40 levels, with leaves and places that take each scan to the bottom: a nominal (scan for
/// nominals), data ranges (data counting, signatures) and a foldable data count. The number is
/// 1 because the scan for counting `≥2` stops at the first 2, and because a model is then one
/// chain, which a debug build can afford.
#[test]
fn forty_levels_are_answered_by_every_entry_point() {
    let deep = |leaf: &str| nested(1, 40, leaf);
    let data =
        |ce: &str| deep(&ce.replace("RANGE", r#"DataOneOf("1"^^xsd:integer "2"^^xsd:integer)"#));
    for shape in [
        sub(":A", &deep(":B")),
        sub(&deep(":B"), ":A"),
        format!("DisjointClasses(:A {})", deep(":B")),
        format!("ObjectPropertyRange(:r {})", deep(":B")),
        sub(":A", &deep("ObjectOneOf(:o)")),
        sub(":A", &data("DataExactCardinality(2 :p RANGE)")),
        sub(":A", &data("DataMinCardinality(3 :p RANGE)")),
        sub(":A", &format!("ObjectAllValuesFrom(:r {})", deep(":B"))),
        sub(&format!("ObjectAllValuesFrom(:r {})", deep(":B")), ":A"),
        format!("ClassAssertion({} :i)", deep("ObjectOneOf(:o)")),
        format!("{} ClassAssertion(:A :i)", sub(":A", &deep(":B"))),
    ] {
        let o = onto(std::slice::from_ref(&shape));
        assert!(unsat(&classify(&o).unwrap()).len() <= 1, "{shape}");
        classify_saturation_only(&o).unwrap();
        assert!(is_consistent(&o).unwrap(), "{shape}");
        if shape.contains("ClassAssertion") {
            realize(&o).unwrap();
        }
    }
}

/// The diagnostic that names the constructors outside a fragment.
#[test]
fn forty_levels_have_their_constructors_listed() {
    let o = onto(&[sub(":A", &nested(2, 40, ":B"))]);
    let internal = owl_dl_core::convert::convert_ontology(&o).unwrap();
    let features: Vec<String> = cb_fragment_features(&internal).into_iter().collect();
    assert_eq!(features, ["Max", "Min"]);
}

/// Depth 300, built directly: the Functional Syntax reader stops at 128 levels.
#[test]
fn three_hundred_levels_are_answered() {
    let b = Build::<RcStr>::new();
    let sup = (0..300).fold(ClassExpression::Class(b.class(iri("B"))), |bce, _| {
        ClassExpression::ObjectExactCardinality {
            n: 2,
            ope: b.object_property(iri("r")).into(),
            bce: Box::new(bce),
        }
    });
    let mut o = onto(&[]);
    o.insert(SubClassOf {
        sub: b.class(iri("A")).into(),
        sup,
    });
    // Not `classify`: a debug build checks each blocking scan against a full one, which
    // takes over a minute on 300 nested witnesses (a release build classifies this in 0.1 s).
    let c = classify_saturation_only(&o).unwrap();
    assert!(unsat(&c).is_empty());
    assert!(!c.is_subclass(&iri("A"), &iri("B")));
    assert!(is_consistent(&o).unwrap());
}
