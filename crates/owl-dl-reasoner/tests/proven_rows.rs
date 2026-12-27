//! `RUSTDL_SKIP_PROVEN_SEARCHES=1` (`src/proven_rows.rs`): a class whose module lies in the
//! saturator's fragment skips its wedge search.
//!
//! NEGATIVES FIRST. In every case of [`CASES`] the class `:C` looks simple but gets a
//! consequence through one kind of activation. Skipping its search on a module that lacks
//! the activated axioms would lose the consequence silently (`incomplete: false`), so
//! `:C` must be refused, or its proven row must have the consequence. The case names the
//! classes that must be refused; all others must be certified, which keeps the case from
//! passing because nothing was certified at all.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::io::Cursor;
use std::sync::Mutex;
use std::time::Duration;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{Classification, classify_top_down_with_timeout};

const FLAG: &str = "RUSTDL_SKIP_PROVEN_SEARCHES";

static ENV: Mutex<()> = Mutex::new(());

/// Every case also has a certifiable pair (`:Free ⊑ :Free2`) and a class outside the
/// fragment (`:N`), so that the ontology does not take the saturation fast path.
const COMMON: &str = "
    SubClassOf(:Free :Free2)
    SubClassOf(:N ObjectUnionOf(:N1 :N2))
";

#[allow(unsafe_code)]
fn classify(body: &str, flag: Option<&str>) -> Classification {
    let _lock = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Ontology(<http://t/x>\n{COMMON}{body}\n)\n"
    );
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut Cursor::new(src), ParserConfiguration::default()).expect("parse ofn");
    // SAFETY: every environment access of this test binary happens under `ENV`.
    unsafe {
        match flag {
            Some(v) => std::env::set_var(FLAG, v),
            None => std::env::remove_var(FLAG),
        }
    }
    let c = classify_top_down_with_timeout(&onto, Duration::from_secs(10)).expect("classify");
    // SAFETY: as above.
    unsafe { std::env::remove_var(FLAG) };
    c
}

fn name(iri: &str) -> String {
    iri.trim_start_matches("http://t/").to_owned()
}

/// The classes certified.
fn certified(c: &Classification) -> BTreeSet<String> {
    c.stats().proven_rows.iter().map(|x| name(x)).collect()
}

/// All classes but `refused` and `:N`.
fn all_but(c: &Classification, refused: &[&str]) -> BTreeSet<String> {
    let all: BTreeSet<String> = c.classes().iter().map(|x| name(x)).collect();
    assert!(refused.iter().all(|r| all.contains(*r)), "{refused:?}");
    all.into_iter()
        .filter(|x| x != "N" && !refused.contains(&x.as_str()))
        .collect()
}

/// Everything the hierarchy says, as text.
fn content(c: &Classification) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = c
        .unsatisfiable_classes()
        .iter()
        .map(|x| format!("{x} is empty"))
        .collect();
    for a in c.classes() {
        for b in c.classes() {
            if c.is_subclass(a, b) {
                out.insert(format!("{a} below {b}"));
            }
        }
    }
    out
}

enum Gets {
    /// `:C` is below this class.
    Super(&'static str),
    /// `:C` is empty.
    Empty,
    /// Nothing: the axiom blocks although no consequence is known without another
    /// blocking axiom.
    Nothing,
}
use Gets::{Empty, Nothing, Super};

struct Case {
    name: &'static str,
    body: &'static str,
    gets: Gets,
    /// Classes that must not be certified, beside `:N`. `None`: every class.
    refused: Option<&'static [&'static str]>,
}

/// `:T` is below `:X`, which takes a case split on a covering of three.
macro_rules! t_below_x {
    () => {
        "
    SubClassOf(:T ObjectUnionOf(:P :Q :R))
    SubClassOf(:T :G)
    SubClassOf(ObjectIntersectionOf(:P :G) :X)
    SubClassOf(ObjectIntersectionOf(:Q :G) :X)
    SubClassOf(ObjectIntersectionOf(:R :G) :X)"
    };
}

const CASES: &[Case] = &[
    Case {
        name: "role hierarchy",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubObjectPropertyOf(:r :s)
             SubClassOf(ObjectSomeValuesFrom(:s :A) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "equivalent roles",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             EquivalentObjectProperties(:r :s)
             SubClassOf(ObjectSomeValuesFrom(:s :A) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "inverse",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             InverseObjectProperties(:r :s)
             ObjectPropertyRange(:s :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "inverse, declared the other way round",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             InverseObjectProperties(:s :r)
             ObjectPropertyRange(:s :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "inverse in a filler",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :C) :B)
             SubClassOf(ObjectSomeValuesFrom(:r :B) :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "symmetric",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SymmetricObjectProperty(:r)
             ObjectPropertyRange(:r :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "domain",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             ObjectPropertyDomain(:r :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "domain found by the proven row",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             ObjectPropertyDomain(:r :X)",
        gets: Super("X"),
        refused: Some(&[]),
    },
    Case {
        name: "range",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             ObjectPropertyRange(:r :T)
             SubClassOf(ObjectSomeValuesFrom(:r :X) :Y)",
            t_below_x!()
        ),
        gets: Super("Y"),
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "chain",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:A ObjectSomeValuesFrom(:s :B))
             SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
             SubClassOf(ObjectSomeValuesFrom(:t :B) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        // `:A` has no `r` edge.
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "chain whose range its last link lacks",
        // Each axiom is inside the fragment; the gate refuses the set.
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:A ObjectSomeValuesFrom(:s :B))
             SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
             ObjectPropertyRange(:t :D)
             SubClassOf(ObjectSomeValuesFrom(:t ObjectIntersectionOf(:B :D)) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "transitive",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:A ObjectSomeValuesFrom(:r :B))
             TransitiveObjectProperty(:r)
             SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :B)) :Y)
             SubClassOf(ObjectSomeValuesFrom(:r :B) :X)",
        gets: Super("X"),
        refused: Some(&[]),
    },
    Case {
        name: "conjunction",
        body: concat!(
            "SubClassOf(:C :A)
             SubClassOf(:C :B)
             SubClassOf(ObjectIntersectionOf(:A :B) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        // `:A` and `:B` do not have it alone.
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "conjunction with a universal",
        body: "SubClassOf(:C :A)
             SubClassOf(:C ObjectSomeValuesFrom(:r :B))
             SubClassOf(ObjectIntersectionOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:B))) :D)
             SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :B)) :D)
             SubClassOf(ObjectIntersectionOf(:A :D) :X)",
        gets: Super("X"),
        refused: Some(&["A", "C"]),
    },
    Case {
        name: "union on the left",
        body: concat!(
            "SubClassOf(:C :A)
             SubClassOf(ObjectUnionOf(ObjectIntersectionOf(:A :B) :A) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["A", "C", "T"]),
    },
    Case {
        name: "union in a filler",
        body: concat!(
            "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(ObjectSomeValuesFrom(:r ObjectUnionOf(:A :B)) :T)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["C", "T"]),
    },
    Case {
        name: "at least two on the left",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:C ObjectSomeValuesFrom(:r :B))
             DisjointClasses(:A :B)
             SubClassOf(ObjectMinCardinality(2 :r) :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "self",
        body: "SubClassOf(:C ObjectHasSelf(:r))
             SubClassOf(ObjectSomeValuesFrom(:r :C) :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "self on the left",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(ObjectHasSelf(:r) :X)",
        gets: Nothing,
        refused: Some(&["C"]),
    },
    Case {
        name: "disjointness with a complex member",
        body: "SubClassOf(:C :A)
             SubClassOf(:C :B)
             DisjointClasses(:A ObjectUnionOf(:B :D))",
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "disjointness with a complement",
        body: "SubClassOf(:C :A)
             DisjointClasses(:A ObjectComplementOf(:B))
             DisjointClasses(:A :B)",
        gets: Empty,
        refused: Some(&["A", "C"]),
    },
    Case {
        name: "disjointness found by the proven row",
        body: "SubClassOf(:C :A)
             SubClassOf(:C :B)
             DisjointClasses(:A :B :D)",
        gets: Empty,
        refused: Some(&[]),
    },
    Case {
        name: "Thing on the left",
        body: "SubClassOf(:C :A)
             SubClassOf(owl:Thing ObjectUnionOf(:P :Q))
             SubClassOf(:P :X)
             SubClassOf(:Q :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "Thing on the left, inside the fragment",
        body: "SubClassOf(:C :A)
             SubClassOf(owl:Thing :X)",
        gets: Super("X"),
        refused: Some(&[]),
    },
    Case {
        name: "complement on the left",
        body: "SubClassOf(:C :A)
             SubClassOf(ObjectComplementOf(:B) :X)
             SubClassOf(:B :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "universal on the left",
        body: "SubClassOf(:C :A)
             SubClassOf(ObjectAllValuesFrom(:r owl:Nothing) :X)
             SubClassOf(ObjectSomeValuesFrom(:r owl:Thing) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "universal",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:C :D)
             SubClassOf(:D ObjectAllValuesFrom(:r :B))
             SubClassOf(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B)) :X)",
        gets: Super("X"),
        refused: Some(&["C", "D"]),
    },
    Case {
        name: "maximum on the left",
        body: "SubClassOf(:C :A)
             SubClassOf(ObjectMaxCardinality(0 :r) :X)
             SubClassOf(ObjectMinCardinality(1 :r) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "maximum in a conjunction on the left",
        body: "SubClassOf(:C :A)
             SubClassOf(ObjectIntersectionOf(:A ObjectMaxCardinality(0 :r)) :X)
             SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r owl:Thing)) :X)",
        gets: Super("X"),
        refused: Some(&["A", "C"]),
    },
    Case {
        name: "maximum",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:C ObjectSomeValuesFrom(:r :B))
             SubClassOf(:C :D)
             SubClassOf(:D ObjectMaxCardinality(1 :r))
             SubClassOf(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B)) :X)",
        gets: Super("X"),
        refused: Some(&["C", "D"]),
    },
    Case {
        name: "functional",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:C ObjectSomeValuesFrom(:r :B))
             FunctionalObjectProperty(:r)
             DisjointClasses(:A :B)",
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "functional super-role",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:C ObjectSomeValuesFrom(:s :B))
             SubObjectPropertyOf(:r :f)
             SubObjectPropertyOf(:s :f)
             FunctionalObjectProperty(:f)
             DisjointClasses(:A :B)",
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "inverse functional",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B))
             InverseFunctionalObjectProperty(:r)",
        gets: Super("B"),
        refused: Some(&["A", "C"]),
    },
    Case {
        name: "irreflexive",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             IrreflexiveObjectProperty(:r)",
        gets: Nothing,
        refused: Some(&["C"]),
    },
    Case {
        name: "asymmetric",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             AsymmetricObjectProperty(:r)",
        gets: Nothing,
        refused: Some(&["C"]),
    },
    Case {
        name: "inverse functional alone",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             InverseFunctionalObjectProperty(:r)",
        gets: Nothing,
        refused: Some(&["C"]),
    },
    Case {
        name: "asymmetric and below its inverse",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubObjectPropertyOf(:r ObjectInverseOf(:r))
             AsymmetricObjectProperty(:r)",
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "disjoint roles",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubObjectPropertyOf(:r :s)
             SubObjectPropertyOf(:r :t)
             DisjointObjectProperties(:s :t)",
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "bottom role",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubObjectPropertyOf(:r owl:bottomObjectProperty)",
        gets: Empty,
        // `∃⊥role.⊤ ⊑ ⊥` is inside the fragment.
        refused: Some(&[]),
    },
    Case {
        name: "universal role",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubObjectPropertyOf(:r owl:topObjectProperty)
             SubClassOf(ObjectSomeValuesFrom(owl:topObjectProperty :A) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "nominal",
        body: "SubClassOf(:C ObjectHasValue(:r :a))
             SubClassOf(ObjectOneOf(:a) :A)
             SubClassOf(ObjectSomeValuesFrom(:r :A) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "nominal on the right only",
        body: "SubClassOf(:C ObjectHasValue(:r :a))
             SubClassOf(ObjectSomeValuesFrom(:r ObjectOneOf(:a :b)) :X)",
        gets: Super("X"),
        refused: Some(&["C"]),
    },
    Case {
        name: "nominal in a filler on the left",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
             SubClassOf(ObjectSomeValuesFrom(:r ObjectOneOf(:a)) :X)",
        gets: Nothing,
        refused: Some(&["C"]),
    },
    Case {
        name: "assertion",
        body: "SubClassOf(:C ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
             ClassAssertion(:A :a)
             SubClassOf(ObjectSomeValuesFrom(:r :A) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "reflexivity",
        body: "SubClassOf(:C :A)
             ReflexiveObjectProperty(:r)
             SubClassOf(ObjectSomeValuesFrom(:r :A) :X)",
        gets: Super("X"),
        refused: None,
    },
    Case {
        name: "equivalence, entered from the definition",
        body: concat!(
            "SubClassOf(:C :A)
             EquivalentClasses(:T :A)",
            t_below_x!()
        ),
        gets: Super("X"),
        refused: Some(&["A", "C", "T"]),
    },
    Case {
        name: "equivalence, entered from the name",
        body: "SubClassOf(:C :T)
             EquivalentClasses(:T ObjectUnionOf(:P :Q))
             SubClassOf(:P :X)
             SubClassOf(:Q :X)",
        gets: Super("X"),
        refused: Some(&["C", "T", "P", "Q"]),
    },
    Case {
        name: "disjoint union, entered from a member",
        body: "SubClassOf(:C :P)
             SubClassOf(:C :Q)
             DisjointUnion(:T :P :Q)",
        gets: Empty,
        refused: Some(&["C", "T", "P", "Q"]),
    },
    Case {
        name: "disjoint union, entered from the class",
        body: "SubClassOf(:C :T)
             DisjointUnion(:T :P :Q)
             SubClassOf(:P :X)
             SubClassOf(:Q :X)",
        gets: Super("X"),
        refused: Some(&["C", "T", "P", "Q"]),
    },
    Case {
        name: "functional data property",
        body: r#"SubClassOf(:C DataHasValue(:d "1"^^xsd:integer))
             SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "2"^^xsd:integer)))
             FunctionalDataProperty(:d)"#,
        gets: Empty,
        refused: Some(&["C"]),
    },
    Case {
        name: "data property without a stated range",
        body: r#"SubClassOf(:C DataSomeValuesFrom(:d rdfs:Literal))
             SubClassOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer)) :A)
             DataPropertyDomain(:d :X)"#,
        gets: Super("X"),
        // Data ranges can jointly cover the values of `:d`; atoms cannot say so.
        refused: Some(&["C"]),
    },
    Case {
        name: "data range containment",
        body: r#"SubClassOf(:C DataHasValue(:d "5"^^xsd:integer))
             SubClassOf(DataSomeValuesFrom(:d xsd:integer) :X)"#,
        gets: Super("X"),
        refused: Some(&["C"]),
    },
];

#[test]
fn activated_consequences_survive_and_their_classes_are_refused() {
    let mut failures = Vec::new();
    for case in CASES {
        let on = classify(case.body, Some("1"));
        let off = classify(case.body, None);
        let found = match case.gets {
            Super(x) => {
                on.is_subclass("http://t/C", &format!("http://t/{x}"))
                    && on.unsatisfiable_classes().is_empty()
            }
            Nothing => true,
            Empty => on.unsatisfiable_classes().contains(&"http://t/C"),
        };
        if !found {
            failures.push(format!("{}: the consequence is lost", case.name));
        }
        if content(&on) != content(&off) {
            failures.push(format!("{}: the flag changes the hierarchy", case.name));
        }
        let certified = certified(&on);
        let expected = case.refused.map_or_else(BTreeSet::new, |r| all_but(&on, r));
        let (on, off) = (on.stats(), off.stats());
        if certified != expected {
            failures.push(format!(
                "{}: certified {certified:?}, expected {expected:?}",
                case.name
            ));
        }
        if !off.proven_rows.is_empty() || off.proven_row_sat_hits + off.proven_row_pruned > 0 {
            failures.push(format!("{}: certified with the flag off", case.name));
        }
        if on.completeness_guaranteed() || (on.timed_out_pairs > 0) != (off.timed_out_pairs > 0) {
            failures.push(format!("{}: the flag changes a signal", case.name));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Classes that are certified one by one, but whose modules together activate a blocking
/// axiom, must not taint each other; the classes that do activate it stay refused.
#[test]
fn modules_that_block_only_together_are_certified_apart() {
    let body = concat!(
        "SubClassOf(:A :A1)
         SubClassOf(:B :B1)
         SubClassOf(ObjectIntersectionOf(:A1 :B1) :T)
         SubClassOf(:C :A)
         SubClassOf(:C :B)
         SubClassOf(:C2 :C)
         SubClassOf(:B2 :B)",
        t_below_x!()
    );
    let c = classify(body, Some("1"));
    assert!(c.is_subclass("http://t/C2", "http://t/X"));
    assert!(!c.is_subclass("http://t/B2", "http://t/X"));
    assert_eq!(certified(&c), all_but(&c, &["C", "C2", "T"]));
}

/// Only `=1` turns the flag on.
#[test]
fn other_values_leave_it_off() {
    for v in ["0", "", "true"] {
        assert!(certified(&classify("", Some(v))).is_empty(), "{v:?}");
    }
    let on = certified(&classify("", Some("1")));
    assert_eq!(
        on,
        BTreeSet::from(["Free", "Free2", "N1", "N2"].map(String::from))
    );
}

/// Every class is refused, whatever its module, when an axiom is always active and outside
/// the fragment, or when the ontology as a whole is one the gate's contract leaves out.
#[test]
fn some_axioms_refuse_every_class() {
    for body in [
        "ClassAssertion(:A :a)",
        "ObjectPropertyAssertion(:r :a :b)",
        "NegativeObjectPropertyAssertion(:r :a :b)",
        "SameIndividual(:a :b)",
        "DifferentIndividuals(:a :b)",
        "ReflexiveObjectProperty(:r)",
        // Outside OWL 2 DL: a functional role that is not simple.
        "TransitiveObjectProperty(:r) FunctionalObjectProperty(:r)",
        // Its operands are read as a set, other readers find `:A` empty.
        "DisjointClasses(:A :A :B)",
    ] {
        let body = format!("SubClassOf(:C :A) {body}");
        let c = classify(&body, Some("1"));
        assert!(certified(&c).is_empty(), "{body}");
    }
}

/// An axiom that conversion drops could have been about any class.
#[test]
fn a_dropped_axiom_refuses_every_class() {
    let body = "SubClassOf(:C ObjectSomeValuesFrom(:r :A))
        SubClassOf(:B DataAllValuesFrom(:d xsd:hexBinary))";
    let c = classify(body, Some("1"));
    assert!(!c.stats().dropped.is_empty(), "the case no longer drops");
    assert!(certified(&c).is_empty());
}
