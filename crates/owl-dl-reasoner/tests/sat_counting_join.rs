//! Counting and union rules of the EL saturation, through `classify --saturation-only`:
//! `≥n R.B` as one operand of a left side, a told at-most against the successors that are
//! known, and what the members of a union have in common.
//!
//! Each rule has its negatives first: what it must not conclude, one per way to count a
//! successor twice or to read a union in part.  `HermiT` agrees with every verdict
//! (2026-12-29), except where a test says that it asserts a miss.
//!
//! Run: `cargo test -p owl-dl-reasoner --test sat_counting_join`

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::ir::ConceptExpr;
use owl_dl_core::ontology::Axiom;
use owl_dl_reasoner::{Classification, ProveEntailmentResult};
use std::io::Cursor;

/// `body` as an ontology, with every class and role that the tests use declared.
fn parse(body: &str) -> SetOntology<RcStr> {
    let mut src = String::from(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/x>\n",
    );
    let declare = |kind: &str, names: &[&str]| -> String {
        let one = |n: &&str| format!("Declaration({kind}(:{n}))\n");
        names.iter().map(one).collect()
    };
    src += &declare("Class", &["A", "B", "C", "D", "E", "F", "W", "X", "Y"]);
    src += &declare("ObjectProperty", &["r", "s", "t"]);
    src += &declare("DataProperty", &["p", "q"]);
    src += &declare("NamedIndividual", &["a", "b"]);
    src += body;
    src += "\n)\n";
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

fn closure(body: &str) -> Classification {
    owl_dl_reasoner::classify_saturation_only(&parse(body)).expect("classify")
}

fn below(body: &str, sub: &str, sup: &str) -> bool {
    let c = closure(body);
    assert!(
        !empty_in(&c, sub),
        ":{sub} is empty, so the pair says nothing"
    );
    c.is_subclass(&format!("http://t/{sub}"), &format!("http://t/{sup}"))
}

fn empty_in(c: &Classification, class: &str) -> bool {
    c.unsatisfiable_classes()
        .contains(&format!("http://t/{class}").as_str())
}

fn empty(body: &str, class: &str) -> bool {
    empty_in(&closure(body), class)
}

// ------------------------------------------- `≥n R.B` as one operand of a left side

#[test]
fn a_min_operand_waits_for_the_count_and_for_the_others() {
    const DEF: &str = "SubClassOf(ObjectIntersectionOf(:B ObjectMinCardinality(2 :r :C)) :W)\n";
    // One successor, or a smaller or unrelated count.
    for told in [
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectMinCardinality(1 :r :C)",
        "ObjectMinCardinality(3 :s :C)",
        "ObjectMinCardinality(3 :r :D)",
    ] {
        assert!(!below(
            &format!("{DEF} SubClassOf(:X :B) SubClassOf(:X {told})"),
            "X",
            "W"
        ));
    }
    // Without `B`.
    assert!(!below(
        &format!("{DEF} SubClassOf(:X ObjectMinCardinality(2 :r :C))"),
        "X",
        "W"
    ));
    // Two edges that may be one.
    assert!(!below(
        &format!(
            "{DEF} SubClassOf(:X :B) SubClassOf(:D :C) SubClassOf(:E :C)
             SubClassOf(:X ObjectSomeValuesFrom(:r :D)) SubClassOf(:X ObjectSomeValuesFrom(:r :E))"
        ),
        "X",
        "W"
    ));
}

#[test]
fn a_min_operand_is_read() {
    const DEF: &str = "SubClassOf(ObjectIntersectionOf(:B ObjectMinCardinality(2 :r :C)) :W)\n
                       SubClassOf(:X :B) SubClassOf(:D :C) SubClassOf(:E :C)\n";
    for told in [
        "SubClassOf(:X ObjectMinCardinality(2 :r :C))",
        "SubClassOf(:X ObjectMinCardinality(3 :r :D))",
        "DisjointClasses(:D :E) SubClassOf(:X ObjectSomeValuesFrom(:r :D))
         SubClassOf(:X ObjectSomeValuesFrom(:r :E))",
    ] {
        assert!(below(&format!("{DEF}{told}"), "X", "W"), "{told}");
    }
    // Unqualified, in a definition, with an existential head, and with an empty one.
    let two = "SubClassOf(:X :B) SubClassOf(:X ObjectMinCardinality(2 :r :C))";
    let operands = "ObjectIntersectionOf(:B ObjectMinCardinality(2 :r))";
    assert!(below(
        &format!("{two} EquivalentClasses(:W {operands})"),
        "X",
        "W"
    ));
    assert!(below(
        &format!(
            "{two} SubClassOf({operands} ObjectSomeValuesFrom(:s :F))
             SubClassOf(ObjectSomeValuesFrom(:s :F) :W)"
        ),
        "X",
        "W"
    ));
    assert!(empty(
        &format!("{two} SubClassOf({operands} owl:Nothing)"),
        "X"
    ));
}

// ------------------------------------------- a told at-most against known successors

/// `C` and `D` are disjoint and in `E`.
const PAIR: &str = "SubClassOf(:C :E) SubClassOf(:D :E) DisjointClasses(:C :D)\n";

fn told(class: &str, sups: &[&str]) -> String {
    let axiom = |sup: &&str| format!("SubClassOf(:{class} {sup})\n");
    sups.iter().map(axiom).collect()
}

#[test]
fn successors_that_may_be_the_same_do_not_break_an_at_most() {
    // `C` and `D` may share an instance.
    // Each is disjoint with a third class, not with the other.
    let open =
        "SubClassOf(:C :E) SubClassOf(:D :E) DisjointClasses(:C :Y) DisjointClasses(:D :Y)\n";
    let two = [
        "ObjectMaxCardinality(1 :r :E)",
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectSomeValuesFrom(:r :D)",
    ];
    assert!(!empty(&format!("{open}{}", told("X", &two)), "X"));
    let two = [
        "ObjectMaxCardinality(2 :r :E)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectMinCardinality(2 :r :D)",
    ];
    assert!(!empty(&format!("{open}{}", told("X", &two)), "X"));
    // A filler and a class below it: the two `C` are two of the three `E`.
    let sub = [
        "ObjectMaxCardinality(3 :r :E)",
        "ObjectMinCardinality(3 :r :E)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectSomeValuesFrom(:r :C)",
    ];
    assert!(!empty(&format!("{PAIR}{}", told("X", &sub)), "X"));
    // The same filler twice, by an edge and by keys: 3, not 2 + 3 + 1.
    let same = [
        "ObjectMaxCardinality(3 :r :E)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectMinCardinality(3 :r :C)",
        "ObjectSomeValuesFrom(:r :C)",
    ];
    assert!(!empty(&format!("{PAIR}{}", told("X", &same)), "X"));
    // The same successor by two roles below `t`.
    let roles = "SubObjectPropertyOf(:r :t) SubObjectPropertyOf(:s :t)\n";
    let by_two = [
        "ObjectMaxCardinality(2 :t :E)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectMinCardinality(2 :s :C)",
    ];
    assert!(!empty(&format!("{PAIR}{roles}{}", told("X", &by_two)), "X"));
}

#[test]
fn an_at_most_counts_only_its_own_successors() {
    // Outside the filler, by another role, by a super-role, or predecessors.
    let c_and_d = ["ObjectSomeValuesFrom(:r :C)", "ObjectSomeValuesFrom(:r :D)"];
    for (extra, most) in [
        ("", "ObjectMaxCardinality(1 :r :C)"),
        ("", "ObjectMaxCardinality(1 :s :E)"),
        (
            "SubObjectPropertyOf(:s :r)",
            "ObjectMaxCardinality(1 :s :E)",
        ),
        ("", "ObjectMaxCardinality(2 :r :E)"),
        ("", "ObjectMaxCardinality(0 :r :F)"),
        ("", "ObjectMaxCardinality(0 :r ObjectUnionOf(:F :W))"),
        ("", "ObjectMaxCardinality(0 :s)"),
        ("", "ObjectMaxCardinality(1 ObjectInverseOf(:r) :E)"),
        ("", "ObjectMaxCardinality(0 ObjectInverseOf(:r))"),
    ] {
        let body = format!(
            "{PAIR}{extra}\n{}{}",
            told("X", &[most]),
            told("X", &c_and_d)
        );
        assert!(!empty(&body, "X"), "{extra} {most}");
    }
    // One edge by `r`, and three to the same filler by a role that is not below it.
    let other = [
        "ObjectMaxCardinality(2 :r :E)",
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectMinCardinality(3 :s :C)",
    ];
    assert!(!empty(&format!("{PAIR}{}", told("X", &other)), "X"));
    // The same with one edge each.
    let other = [
        "ObjectMaxCardinality(1 :r :E)",
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectSomeValuesFrom(:s :D)",
    ];
    assert!(!empty(&format!("{PAIR}{}", told("X", &other)), "X"));
    // An at-most on one side of an axiom says nothing to a class that is not under it.
    let left =
        "SubClassOf(ObjectIntersectionOf(:A :B) ObjectMaxCardinality(1 :r :E)) SubClassOf(:X :A)";
    assert!(!empty(
        &format!("{PAIR}{left}\n{}", told("X", &c_and_d)),
        "X"
    ));
}

#[test]
fn nominals_count_once() {
    // `a` and `b` may be the same individual.
    let two = [
        "ObjectMaxCardinality(1 :r)",
        "ObjectSomeValuesFrom(:r ObjectOneOf(:a))",
        "ObjectSomeValuesFrom(:r ObjectOneOf(:b))",
    ];
    assert!(!empty(&told("X", &two), "X"));
    assert!(empty(
        &format!("{}DifferentIndividuals(:a :b)", told("X", &two)),
        "X"
    ));
    // An individual in `C` may be one of the two `C`.
    let one_of = [
        "ObjectMaxCardinality(2 :r)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectSomeValuesFrom(:r ObjectOneOf(:a))",
    ];
    assert!(!empty(
        &format!("{}ClassAssertion(:C :a)", told("X", &one_of)),
        "X"
    ));
    assert!(empty(
        &format!("{PAIR}{}ClassAssertion(:D :a)", told("X", &one_of)),
        "X"
    ));
}

/// Values are not counted against an at-most, whether they are the same value (`1`, `1.0`) or
/// not (`1`, `2`, a miss): it is not for these rules to say (#915).
#[test]
fn an_at_most_on_a_data_property_is_left_out() {
    for other in ["\"1.0\"^^xsd:decimal", "\"2\"^^xsd:integer"] {
        let two = [
            "DataMaxCardinality(1 :p)",
            "DataHasValue(:q \"1\"^^xsd:integer)",
            &format!("DataHasValue(:q {other})"),
        ];
        // `p` itself has no value in the second one.
        let two = told("X", &two);
        assert!(!empty(&two.replace(":q", ":p"), "X"));
        assert!(!empty(&format!("SubDataPropertyOf(:q :p) {two}"), "X"));
    }
    // Nor does a minimum on one count for more than one edge (a miss too).
    let told = told(
        "X",
        &[
            "DataMinCardinality(2 :p xsd:string)",
            "DataHasValue(:p \"7\"^^xsd:integer)",
        ],
    );
    let three = "SubClassOf(DataMinCardinality(3 :p) :W)";
    assert!(!below(&format!("{told}{three}"), "X", "W"));
}

#[test]
fn a_broken_at_most_makes_the_class_empty() {
    for sups in [
        // Told counts: the same filler, a smaller one, unqualified, zero.
        &[
            "ObjectMaxCardinality(2 :r :E)",
            "ObjectMinCardinality(3 :r :E)",
        ][..],
        &[
            "ObjectMaxCardinality(2 :r :E)",
            "ObjectMinCardinality(3 :r :C)",
        ],
        &[
            "ObjectMaxCardinality(2 :r)",
            "ObjectMinCardinality(3 :r :E)",
        ],
        &[
            "ObjectMaxCardinality(0 :r :E)",
            "ObjectSomeValuesFrom(:r :C)",
        ],
        &["ObjectMaxCardinality(0 :r)", "ObjectSomeValuesFrom(:r :C)"],
        &[
            "ObjectMaxCardinality(0 :r ObjectUnionOf(:A :C))",
            "ObjectSomeValuesFrom(:r :C)",
        ],
        &[
            "ObjectMaxCardinality(0 :r ObjectUnionOf(:C :F))",
            "ObjectSomeValuesFrom(:r :F)",
        ],
        // Disjoint fillers: one and one, two and one, two and two.
        &[
            "ObjectMaxCardinality(1 :r :E)",
            "ObjectSomeValuesFrom(:r :C)",
            "ObjectSomeValuesFrom(:r :D)",
        ],
        &[
            "ObjectMaxCardinality(1 :r)",
            "ObjectSomeValuesFrom(:r :C)",
            "ObjectSomeValuesFrom(:r :D)",
        ],
        &[
            "ObjectMaxCardinality(2 :r :E)",
            "ObjectMinCardinality(2 :r :C)",
            "ObjectSomeValuesFrom(:r :D)",
        ],
        &[
            "ObjectExactCardinality(2 :r :E)",
            "ObjectExactCardinality(2 :r :C)",
            "ObjectExactCardinality(2 :r :D)",
        ],
        &[
            "ObjectIntersectionOf(:B ObjectMaxCardinality(3 :r :E))",
            "ObjectMinCardinality(2 :r :C)",
            "ObjectMinCardinality(2 :r :D)",
        ],
    ] {
        assert!(
            empty(&format!("{PAIR}{}", told("X", sups)), "X"),
            "{sups:?}"
        );
    }
}

#[test]
fn the_parts_of_a_count_can_come_from_anywhere() {
    // Sub-roles, a superclass, and a left side with two operands.
    let roles = "SubObjectPropertyOf(:r :t) SubObjectPropertyOf(:s :t)\n";
    let parts = format!(
        "{roles}{PAIR}{}{}SubClassOf(:X :A) SubClassOf(:X :B) SubClassOf(:X :F)
         SubClassOf(ObjectIntersectionOf(:A :B) ObjectMaxCardinality(2 :t :E))",
        told("F", &["ObjectMinCardinality(2 :s :C)"]),
        told("B", &["ObjectSomeValuesFrom(:r :D)"])
    );
    assert!(empty(&parts, "X"));
    assert!(!empty(&parts, "F"));
    // The filler `E` itself is told too, and overlaps both of the others.
    let first = [
        "ObjectMinCardinality(2 :r :E)",
        "ObjectMinCardinality(2 :r :C)",
        "ObjectMinCardinality(2 :r :D)",
        "ObjectMaxCardinality(3 :r :E)",
    ];
    let body = format!("{PAIR}DisjointClasses(:E :Y) {}", told("X", &first));
    assert!(empty(&body, "X"));
}

/// The disjointness is between `∃t.A` and `∃t.B`, and `t` is transitive, so the fillers are
/// known to be distinct only after their own chains are complete (nine classes of Uberon).
#[test]
fn a_disjointness_that_is_derived_late_counts() {
    let body = format!(
        "TransitiveObjectProperty(:t)
         SubClassOf(ObjectIntersectionOf(ObjectSomeValuesFrom(:t :A) ObjectSomeValuesFrom(:t :B))
             owl:Nothing)
         SubClassOf(:C :E) SubClassOf(:D :E)
         SubClassOf(:C ObjectSomeValuesFrom(:t :F)) SubClassOf(:F ObjectSomeValuesFrom(:t :A))
         SubClassOf(:D ObjectSomeValuesFrom(:t :Y)) SubClassOf(:Y ObjectSomeValuesFrom(:t :B))
         {}",
        told(
            "X",
            &[
                "ObjectExactCardinality(2 :r :E)",
                "ObjectExactCardinality(2 :r :C)",
                "ObjectExactCardinality(2 :r :D)",
            ]
        )
    );
    assert!(empty(&body, "X"));
    let without = body.replace("owl:Nothing", ":W");
    assert!(!empty(&without, "X"));
}

/// `X` has the two `C` by a chain of four steps, when its own edges have been counted already.
#[test]
fn a_key_that_comes_after_the_edges_counts() {
    let body = format!(
        "{PAIR}{}SubObjectPropertyOf(ObjectPropertyChain(:t :t) :s)
         SubObjectPropertyOf(ObjectPropertyChain(:s :t) :s)
         SubClassOf(:X ObjectSomeValuesFrom(:t :W)) SubClassOf(:W ObjectSomeValuesFrom(:t :A))
         SubClassOf(:A ObjectSomeValuesFrom(:t :B)) SubClassOf(:B ObjectSomeValuesFrom(:t :F))
         SubClassOf(ObjectSomeValuesFrom(:s :F) :Y) SubClassOf(:Y ObjectMinCardinality(2 :r :C))",
        told(
            "X",
            &[
                "ObjectMaxCardinality(2 :r :E)",
                "ObjectSomeValuesFrom(:r :C)",
                "ObjectSomeValuesFrom(:r :D)",
            ]
        )
    );
    assert!(empty(&body, "X"));
    assert!(!empty(&body, "Y"));
}

/// `from ⊑ to`, known only after a chain has grown by one role `steps` times: `from` gets
/// `∃s.P₂`, `∃s.P₃`, and so on one after the other. All other facts are processed in between.
fn late(from: &str, to: &str, steps: u32) -> String {
    use std::fmt::Write as _;
    let mut out = format!(
        "SubObjectPropertyOf(ObjectPropertyChain(:t :t) :s)
         SubObjectPropertyOf(ObjectPropertyChain(:s :t) :s)
         SubClassOf(:{from} ObjectSomeValuesFrom(:t :P{from}1))
         SubClassOf(ObjectSomeValuesFrom(:s :P{from}{steps}) :{to})"
    );
    for i in 1..steps {
        let next = i + 1;
        let _ = writeln!(
            out,
            "SubClassOf(:P{from}{i} ObjectSomeValuesFrom(:t :P{from}{next}))"
        );
    }
    out
}

/// Sabotage: counting again only for a new partner, not for a new class that is counted, fails.
#[test]
fn a_filler_that_comes_under_the_qualifier_late_counts() {
    let body = |sup: &str| {
        format!(
            "DisjointClasses(:C :D) SubClassOf(:D :E) SubClassOf(:X ObjectMaxCardinality(1 :r :E))
             SubClassOf(:X ObjectSomeValuesFrom(:r :C)) SubClassOf(:X ObjectSomeValuesFrom(:r :D))
             {}",
            late("C", sup, 8)
        )
    };
    assert!(!empty(&body("F"), "X"));
    assert!(empty(&body("E"), "X"));
}

/// Large counts on few edges, and two fillers that may be the same with different counts.
///
/// Sabotage: taking each edge for one successor in the quick test, or the first filler of a
/// group whatever it counts for, fails.
#[test]
fn a_few_edges_can_count_for_many() {
    let pair = |most: u32| {
        format!(
            "DisjointClasses(:C :D) SubClassOf(:X ObjectMinCardinality(4 :r :C))
             SubClassOf(:X ObjectMinCardinality(4 :r :D)) SubClassOf(:X ObjectMaxCardinality({most} :r))"
        )
    };
    assert!(!empty(&pair(8), "X"));
    assert!(empty(&pair(7), "X"));
    let (one, three) = (
        "ObjectSomeValuesFrom(:r :C)",
        "ObjectMinCardinality(3 :r :D)",
    );
    for (first, second) in [(one, three), (three, one)] {
        let body = |most: u32| {
            format!(
                "DisjointClasses(:E :F) SubClassOf(:C :E) SubClassOf(:D :E)
                 SubClassOf(:X {first}) SubClassOf(:X {second})
                 SubClassOf(:X ObjectMaxCardinality({most} :r))
                 SubClassOf(:Y ObjectSomeValuesFrom(:r :F)) {}",
                late("X", "Y", 8)
            )
        };
        assert!(!empty(&body(4), "X"));
        assert!(empty(&body(3), "X"), "{first} {second}");
    }
}

/// `U` and `V` have the same disjoint classes when the first count looks at them, and become
/// disjoint before the last successor of `X` is known.
///
/// Sabotage: keeping the group of a filler whose classes change fails.
#[test]
fn fillers_that_become_disjoint_between_two_counts_count_apart() {
    let some = |c: &str, t: &str| format!("SubClassOf(:{c} ObjectSomeValuesFrom(:r :{t}))\n");
    let body = |last: &str| {
        [
            "DisjointClasses(:G :W0 :W1 :W2) DisjointClasses(:K1 :K2)
             SubClassOf(:U :G) SubClassOf(:V :G) SubClassOf(:X ObjectMaxCardinality(4 :r))"
                .to_owned(),
            ["U", "V", "W0"].map(|t| some("X", t)).concat(),
            some("First", "W1") + &some("Last", last),
            late("U", "K1", 8) + &late("V", "K2", 8),
            // `X` gets `First`, then `Last`.
            late("X", "First", 3) + "SubClassOf(ObjectSomeValuesFrom(:s :PX16) :Last)\n",
            (3..16)
                .map(|i| format!("SubClassOf(:PX{i} ObjectSomeValuesFrom(:t :PX{}))\n", i + 1))
                .collect::<Vec<_>>()
                .concat(),
        ]
        .concat()
    };
    assert!(!empty(&body("W1"), "X"));
    assert!(empty(&body("W2"), "X"));
}

/// `prove` cites the at-most, also behind one on a data property that is left out: the rules
/// are matched to their axioms by position.
#[test]
fn a_proof_cites_the_at_most() {
    let onto = parse(
        "SubClassOf(:A DataMaxCardinality(1 :p xsd:integer))
         SubClassOf(:X ObjectMaxCardinality(2 :r :E)) SubClassOf(:X ObjectMinCardinality(3 :r :E))
         SubClassOf(:Y ObjectMaxCardinality(3 :s :E)) SubClassOf(:Y ObjectMinCardinality(4 :s :E))",
    );
    for (class, max, min) in [("X", 2, 3), ("Y", 3, 4)] {
        let iri = format!("http://t/{class}");
        let proof =
            owl_dl_reasoner::prove_entailment(&onto, &iri, "http://www.w3.org/2002/07/owl#Nothing");
        let Ok(ProveEntailmentResult::SaturatorProof(data)) = proof else {
            panic!("no proof for {class}: {proof:?}");
        };
        let internal = owl_dl_core::convert::convert_ontology(&onto).unwrap();
        let cited = |node: &owl_dl_saturation::proof::ProofNode| -> Vec<ConceptExpr> {
            let sup = |a: &owl_dl_saturation::proof::AxiomRef| match &internal.axioms[a.0] {
                Axiom::SubClassOf { sup, .. } => internal.concepts.get(*sup).clone(),
                other => panic!("{other:?}"),
            };
            node.axiom_refs.iter().map(sup).collect()
        };
        let clash = cited(&data.root);
        assert!(
            matches!(clash[..], [ConceptExpr::Max(n, ..)] if n == max),
            "{clash:?}"
        );
        let told: Vec<_> = data.root.premises.iter().flat_map(cited).collect();
        assert!(
            matches!(told[..], [ConceptExpr::Min(n, ..)] if n == min),
            "{told:?}"
        );
    }
}

/// `≥3 r.E ⊑ ≥2 r` needs no axiom, and the edge that an exact cardinality gives is its own.
///
/// Sabotage: recording that step as a told one, or checking the edge against the whole right
/// side only, fails.
#[test]
fn a_proof_by_counting_is_whole() {
    for told in [
        "SubClassOf(:X ObjectMaxCardinality(1 :r)) SubClassOf(:X ObjectMinCardinality(3 :r :E))",
        "SubClassOf(:X ObjectMaxCardinality(0 :r :E)) SubClassOf(:X ObjectExactCardinality(2 :r :E))",
    ] {
        let onto = parse(told);
        let nothing = "http://www.w3.org/2002/07/owl#Nothing";
        let proof = owl_dl_reasoner::prove_entailment(&onto, "http://t/X", nothing);
        let Ok(ProveEntailmentResult::SaturatorProof(data)) = proof else {
            panic!("{told}: {proof:?}");
        };
        let gaps = owl_dl_reasoner::proof_gaps(&data.root);
        assert!(gaps.is_empty(), "{told}: {gaps:?}");
        let internal = owl_dl_core::convert::convert_ontology(&onto).unwrap();
        let check = owl_dl_reasoner::check_proof_with_content(&data.root, &internal);
        assert!(check.is_ok(), "{told}: {check:?}");
    }
}

/// The saturator does not record how it leaves out the empty member of a union, so the step
/// proof has a premise without a derivation. The answer is then the axioms.
///
/// Sabotage: returning the step proof whatever it lacks fails.
#[test]
fn a_proof_with_an_unproved_step_becomes_the_axioms() {
    let onto = parse(
        "SubClassOf(:X ObjectUnionOf(:A :B)) SubClassOf(:B :Y) SubClassOf(:C :D)
         SubClassOf(:A ObjectMinCardinality(2 :r :E)) SubClassOf(:A ObjectMaxCardinality(1 :r :E))",
    );
    let (proof, flags) =
        owl_dl_reasoner::prove_entailment_rcstr_reporting(&onto, "http://t/X", "http://t/Y")
            .unwrap();
    let ProveEntailmentResult::JustificationFallback(j) = proof else {
        panic!("{proof:?}");
    };
    assert_eq!(j.axioms.len(), 4, "{:?}", j.axioms);
    assert!(!flags.incomplete);
    // A proof without a gap stays.
    let (proof, _) =
        owl_dl_reasoner::prove_entailment_rcstr_reporting(&onto, "http://t/C", "http://t/D")
            .unwrap();
    assert!(matches!(proof, ProveEntailmentResult::SaturatorProof(_)));
}

// ------------------------------------------- what the members of a union have in common

const UNION: &str = "SubClassOf(:X ObjectUnionOf(:A :B :C))\n";

#[test]
fn a_union_needs_all_its_members() {
    // `C` is not in `D`.
    let two = "SubClassOf(:A :D) SubClassOf(:B :D)\n";
    assert!(!below(&format!("{UNION}{two}"), "X", "D"));
    // One member is not a class, so the union is not read, whatever the others share.
    let part = "SubClassOf(:X ObjectUnionOf(:A :B ObjectAllValuesFrom(:r :F)))";
    assert!(!below(&format!("{part}{two}"), "X", "D"));
    // The other way round, a member does not get what the union has.
    let up = "SubClassOf(:X :D)";
    assert!(!below(&format!("{UNION}{up}"), "A", "D"));
    // The members share the filler of their edges, but not the role.
    let edges = "SubClassOf(:A ObjectSomeValuesFrom(:r :F)) SubClassOf(:B ObjectSomeValuesFrom(:r :F))
                 SubClassOf(:C ObjectSomeValuesFrom(:s :F)) SubClassOf(ObjectSomeValuesFrom(:r :F) :W)";
    assert!(!below(&format!("{UNION}{edges}"), "X", "W"));
}

#[test]
fn a_union_has_what_its_members_share() {
    let three = "SubClassOf(:A :D) SubClassOf(:B :D)";
    assert!(below(
        &format!("{UNION}{three} SubClassOf(:C :D)"),
        "X",
        "D"
    ));
    // An empty member does not count, however late that is found.
    let gone =
        "SubClassOf(:C ObjectSomeValuesFrom(:r :F)) SubClassOf(:F ObjectSomeValuesFrom(:s :Y))
                SubClassOf(:Y owl:Nothing)";
    assert!(below(&format!("{UNION}{three} {gone}"), "X", "D"));
    // Through a class of the engine: `∃r.F` has no name.
    let edges =
        "SubClassOf(:A ObjectSomeValuesFrom(:r :F)) SubClassOf(:B ObjectSomeValuesFrom(:r :F))
                 SubClassOf(:C ObjectSomeValuesFrom(:r :E)) SubClassOf(:E :F)
                 SubClassOf(ObjectIntersectionOf(:X ObjectSomeValuesFrom(:r :F)) :W)
                 SubClassOf(:Y ObjectSomeValuesFrom(:t :X))
                 SubClassOf(ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:r :F)) :D)";
    let body = format!("{UNION}{edges}");
    assert!(below(&body, "X", "W"));
    assert!(below(&body, "Y", "D"));
}

/// What one union gets, the next one needs.
#[test]
fn unions_of_unions_are_joined_until_nothing_changes() {
    let body = "SubClassOf(:X ObjectUnionOf(:Y :W)) SubClassOf(:Y ObjectUnionOf(:A :B))
                DisjointUnion(:W :C :E)
                SubClassOf(:A :D) SubClassOf(:B :D) SubClassOf(:C :D) SubClassOf(:E :D)";
    assert!(below(body, "X", "D"));
}
