//! `RUSTDL_UNREAD_ROLES` (`src/unread.rs`): `classify` without the existentials that nothing
//! reads.
//!
//! [`CASES`] has one ontology per row of the tables in
//! `docs/superpowers/specs/2026-12-31-unread-existentials.md`. Where the row says that a role is
//! read, or that an ontology is refused, leaving out the axiom would lose the entailment named
//! with it. `HermiT` confirms each: entailed by the ontology, and not without the axioms of the
//! first line. The exceptions are marked.

#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::io::Cursor;
use std::sync::Mutex;
use std::time::Duration;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::{Classification, UnreadStats, classify_with_budget};

static ENV: Mutex<()> = Mutex::new(());

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\nOntology(<http://t/x>\n{body}\n)\n"
    );
    let mut reader = Cursor::new(src);
    let (onto, _) = read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}

#[allow(unsafe_code)]
fn with_env<R>(vars: &[(&str, &str)], run: impl FnOnce() -> R) -> R {
    let _lock = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let before: Vec<_> = vars.iter().map(|(k, _)| std::env::var_os(k)).collect();
    // SAFETY: every environment access of this test binary happens under `ENV`.
    vars.iter()
        .for_each(|(k, v)| unsafe { std::env::set_var(k, v) });
    let out = run();
    for ((k, _), old) in vars.iter().zip(before) {
        // SAFETY: as above.
        unsafe {
            match old {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    out
}

const PAIR: Option<Duration> = Some(Duration::from_secs(10));
const ON: (&str, &str) = ("RUSTDL_UNREAD_ROLES", "1");
const OFF: (&str, &str) = ("RUSTDL_UNREAD_ROLES", "0");
const MODEL: (&str, &str) = ("RUSTDL_SHARED_MODEL", "1");
const NO_MODEL: (&str, &str) = ("RUSTDL_SHARED_MODEL", "0");
const ANY: (&str, &str) = ("RUSTDL_UNREAD_ROLES_MIN", "1");

/// The limits that are short by default, so that an answer does not depend on the load of the
/// machine. What a test sets itself comes after these.
const AMPLE: [(&str, &str); 7] = [
    ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000"),
    ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "600000"),
    ("RUSTDL_CLASSIFY_DERIVED_SAME_MS", "600000"),
    ("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS", "600000"),
    ("RUSTDL_LABEL_CACHE_TIMEOUT_MS", "600000"),
    ("RUSTDL_WEDGE_BLOCK_VERIFY_MS", "600000"),
    ("RUSTDL_WEDGE_RECHECK_MS", "600000"),
];

fn classify(body: &str, vars: &[(&str, &str)]) -> Classification {
    let onto = parse(body);
    with_env(&[&AMPLE[..], vars].concat(), || {
        classify_with_budget(&onto, PAIR, None).expect("classify")
    })
}

fn unread(c: &Classification) -> UnreadStats {
    c.stats().unread.expect("the flag is on")
}

fn iri(name: &str) -> String {
    format!("http://t/{name}")
}

type Answers = (
    bool,
    BTreeSet<String>,
    BTreeSet<(String, String)>,
    BTreeSet<String>,
);

/// Consistency, empty classes, all pairs, and all classes.
fn answers(c: &Classification) -> Answers {
    let classes: BTreeSet<String> = c.classes().iter().cloned().collect();
    let pairs = (classes.iter())
        .flat_map(|a| classes.iter().map(move |b| (a.clone(), b.clone())))
        .filter(|(a, b)| c.is_subclass(a, b))
        .collect();
    let empty = c.unsatisfiable_classes().into_iter().map(str::to_owned);
    (c.stats().inconsistent, empty.collect(), pairs, classes)
}

/// What the ontology of a case entails.
#[derive(Clone, Copy, Debug)]
enum Entails {
    Sub(&'static str, &'static str),
    Empty(&'static str),
    Inconsistent,
    /// Nothing that needs the axioms.
    Nothing,
}
use Entails::{Empty, Inconsistent, Nothing, Sub};

fn holds(c: &Classification, e: Entails) -> bool {
    match e {
        Sub(a, b) => c.is_subclass(&iri(a), &iri(b)),
        Empty(a) => c.unsatisfiable_classes().contains(&iri(a).as_str()),
        Inconsistent => c.stats().inconsistent,
        Nothing => true,
    }
}

/// What becomes of the axioms.
#[derive(Clone, Copy, Debug)]
enum Expect {
    /// This many are left out, and the result stands.
    LeftOut(usize),
    /// All stay, since something reads them.
    Read,
    /// The ontology is refused, for a reason with these words.
    Refused(&'static str),
    /// This many could go, but what stays is not in the EL fragment. Then it takes a checked model
    /// (`RUSTDL_SHARED_MODEL`).
    NotEl(usize),
    /// This many are left out, but a filler is empty, and the axioms to put back are all of them.
    FullRun(usize),
    /// So many are left out after these others were put back.
    PutBack(usize, usize),
}
use Expect::{FullRun, LeftOut, NotEl, PutBack, Read, Refused};

const NOT_EL: &str = "the rest is not in the EL fragment";
const NO_CHECKER: &str = "no checked model can be made of the rest: ";
const RESERVED: &str = "a name of rustdl's own";
const INDIVIDUAL: &str = "names an individual";

/// Name, axioms to leave out, the others, what is expected, and an entailment.
type Case = (&'static str, &'static str, &'static str, Expect, Entails);

const RB: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r :B))";
/// Every element has an `r`-successor.
const ALL: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r owl:Thing))";
const RA: &str = "SubClassOf(:A ObjectHasValue(:r :a))";

#[rustfmt::skip]
const CASES: &[Case] = &[
    // Expressions: the role.
    ("some_left", RB, "SubClassOf(ObjectSomeValuesFrom(:r :B) :E)", Read, Sub("A", "E")),
    ("some_right", RB, "SubClassOf(:E ObjectSomeValuesFrom(:r :F)) SubClassOf(:E ObjectUnionOf(:G ObjectSomeValuesFrom(:r :F)))", NotEl(2), Nothing),
    ("some_defined", RB, "SubClassOf(:A :G) EquivalentClasses(:E ObjectIntersectionOf(:G ObjectSomeValuesFrom(:r :B)))", Read, Sub("A", "E")),
    ("min_left", RB, "SubClassOf(ObjectMinCardinality(1 :r :B) :E)", Read, Sub("A", "E")),
    ("min_right", RB, "SubClassOf(:E ObjectMinCardinality(2 :r :F))", NotEl(1), Nothing),
    ("all_right", RB, "SubClassOf(:A ObjectAllValuesFrom(:r :E)) DisjointClasses(:B :E)", Read, Empty("A")),
    ("all_left", RB, "SubClassOf(ObjectAllValuesFrom(:r :F) :E)", NotEl(1), Nothing),
    ("max_right", RB, "SubClassOf(:A ObjectMaxCardinality(0 :r :B))", Read, Empty("A")),
    ("max_left", RB, "SubClassOf(ObjectMaxCardinality(1 :r :F) :E)", NotEl(1), Nothing),
    ("exact_right", RB, "SubClassOf(:A ObjectExactCardinality(0 :r :B))", Read, Empty("A")),
    ("exact_left", RB, "SubClassOf(ObjectComplementOf(ObjectExactCardinality(0 :r :B)) :E)", Read, Sub("A", "E")),
    ("not_right", RB, "SubClassOf(:A ObjectComplementOf(ObjectSomeValuesFrom(:r :B)))", Read, Empty("A")),
    ("or_right", RB, "SubClassOf(:A ObjectUnionOf(:E ObjectAllValuesFrom(:r ObjectComplementOf(:B))))", Read, Sub("A", "E")),
    ("and_left", RB, "SubClassOf(ObjectIntersectionOf(:A ObjectSomeValuesFrom(:r :B)) :E)", Read, Sub("A", "E")),
    ("self_left", RB, "SubClassOf(ObjectHasSelf(:r) :E)", Read, Nothing),
    ("self_left_value", RA, "ClassAssertion(:A :a) SubClassOf(ObjectHasSelf(:r) owl:Nothing)", Refused(INDIVIDUAL), Inconsistent),
    ("self_right", RB, "SubClassOf(:E ObjectHasSelf(:r))", NotEl(1), Nothing),
    ("value_left", RA, "SubClassOf(ObjectHasValue(:r :a) :E)", Refused(INDIVIDUAL), Sub("A", "E")),
    // Expressions: the filler. Everything is in A.
    ("filler_all_left", ALL, "SubClassOf(owl:Thing :A) SubClassOf(ObjectAllValuesFrom(:s ObjectSomeValuesFrom(:r owl:Thing)) :C)", Read, Sub("A", "C")),
    ("filler_max_left", ALL, "SubClassOf(owl:Thing :A) SubClassOf(ObjectMaxCardinality(0 :s ObjectComplementOf(ObjectSomeValuesFrom(:r owl:Thing))) :C)", Read, Sub("A", "C")),
    ("filler_max_right", ALL, "SubClassOf(owl:Thing :A) SubClassOf(:C ObjectMaxCardinality(0 :s ObjectSomeValuesFrom(:r owl:Thing))) SubClassOf(:C ObjectSomeValuesFrom(:s :E))", Read, Empty("C")),
    ("filler_exact", ALL, "SubClassOf(owl:Thing :A) ClassAssertion(ObjectExactCardinality(0 :s ObjectSomeValuesFrom(:r owl:Thing)) :a) ObjectPropertyAssertion(:s :a :a)", Read, Inconsistent),
    ("filler_some_left", ALL, "SubClassOf(owl:Thing :A) SubClassOf(ObjectSomeValuesFrom(:s ObjectSomeValuesFrom(:r owl:Thing)) :E) SubClassOf(:C ObjectSomeValuesFrom(:s :F))", Read, Sub("C", "E")),
    // Individuals in class axioms.
    ("one_of", RB, "SubClassOf(:B ObjectOneOf(:a)) SubClassOf(:A ObjectOneOf(:a))", Refused(INDIVIDUAL), Sub("A", "B")),
    ("one_of_asserted", RB, "ClassAssertion(ObjectOneOf(:a :b) :c)", NotEl(1), Nothing),
    ("value_asserted", RB, "ClassAssertion(ObjectHasValue(:s :b) :c)", NotEl(1), Nothing),
    ("value_stays", RB, "SubClassOf(:E ObjectHasValue(:s :a)) FunctionalObjectProperty(:s)", Refused(INDIVIDUAL), Nothing),
    // Class axioms.
    ("disjoint_classes", RB, "DisjointClasses(:A ObjectSomeValuesFrom(:r :B))", Read, Empty("A")),
    ("disjoint_union", RB, "DisjointUnion(:E ObjectSomeValuesFrom(:r :B) :F)", Read, Sub("A", "E")),
    ("class_assertion", RB, "ClassAssertion(:A :a) ClassAssertion(ObjectAllValuesFrom(:r ObjectComplementOf(:B)) :a)", Read, Inconsistent),
    ("domain", RB, "ObjectPropertyDomain(:r :E)", Read, Sub("A", "E")),
    ("domain_thing", RB, "ObjectPropertyDomain(:r owl:Thing)", LeftOut(1), Nothing),
    ("domain_expression", ALL, "SubClassOf(owl:Thing :A) ObjectPropertyDomain(:s ObjectComplementOf(ObjectSomeValuesFrom(:r owl:Thing))) ObjectPropertyAssertion(:s :a :b)", Read, Inconsistent),
    ("range", RB, "ObjectPropertyRange(:r :E) DisjointClasses(:B :E)", Read, Empty("A")),
    ("range_thing", RB, "ObjectPropertyRange(:r owl:Thing)", LeftOut(1), Nothing),
    ("range_expression", ALL, "SubClassOf(owl:Thing :A) ObjectPropertyRange(:s ObjectComplementOf(ObjectSomeValuesFrom(:r owl:Thing))) ObjectPropertyAssertion(:s :a :b)", Read, Inconsistent),
    ("data_domain", ALL, "SubClassOf(owl:Thing :A) DataPropertyDomain(:d ObjectComplementOf(ObjectSomeValuesFrom(:r owl:Thing))) DataPropertyAssertion(:d :a \"x\")", Read, Inconsistent),
    ("data_domain_one_of", RB, "DataPropertyDomain(:d ObjectOneOf(:a)) SubClassOf(:A DataSomeValuesFrom(:d xsd:string)) SubClassOf(:B DataSomeValuesFrom(:d xsd:string))", Refused(INDIVIDUAL), Sub("A", "B")),
    ("domain_one_of", RB, "ObjectPropertyDomain(:s ObjectOneOf(:a)) SubClassOf(:A ObjectMinCardinality(1 :s :E)) SubClassOf(:B ObjectMinCardinality(1 :s :E))", Refused(INDIVIDUAL), Sub("A", "B")),
    // Property axioms.
    ("functional", RB, "SubClassOf(:A ObjectSomeValuesFrom(:r :C)) DisjointClasses(:B :C) FunctionalObjectProperty(:r)", Read, Empty("A")),
    ("inverse_functional", RB, "InverseFunctionalObjectProperty(:r)", Read, Nothing),
    ("irreflexive", RB, "IrreflexiveObjectProperty(:r)", Read, Nothing),
    ("asymmetric", RB, "AsymmetricObjectProperty(:r)", Read, Nothing),
    ("negative_assertion", RB, "NegativeObjectPropertyAssertion(:r :b :a)", Read, Nothing),
    ("inverse_functional_value", RA, "ClassAssertion(:A :b) ClassAssertion(:A :c) DifferentIndividuals(:b :c) InverseFunctionalObjectProperty(:r)", Refused(INDIVIDUAL), Inconsistent),
    ("irreflexive_value", RA, "ClassAssertion(:A :a) IrreflexiveObjectProperty(:r)", Refused(INDIVIDUAL), Inconsistent),
    ("asymmetric_value", RA, "ClassAssertion(:A :a) AsymmetricObjectProperty(:r)", Refused(INDIVIDUAL), Inconsistent),
    ("negative_assertion_value", RA, "ClassAssertion(:A :b) NegativeObjectPropertyAssertion(:r :b :a)", Refused(INDIVIDUAL), Inconsistent),
    ("disjoint_properties", RB, "SubObjectPropertyOf(:r :s) SubObjectPropertyOf(:r :t) DisjointObjectProperties(:s :t)", Read, Empty("A")),
    ("bottom", RB, "SubObjectPropertyOf(:r owl:bottomObjectProperty)", Read, Empty("A")),
    ("unread_axioms", RB, "TransitiveObjectProperty(:r) SymmetricObjectProperty(:r) ReflexiveObjectProperty(:r) ObjectPropertyAssertion(:r :a :b) SubObjectPropertyOf(:r :s) SubObjectPropertyOf(ObjectPropertyChain(:r :s) :s)", NotEl(1), Nothing),
    ("top_above", RB, "SubObjectPropertyOf(:r owl:topObjectProperty)", LeftOut(1), Nothing),
    // This entails A ⊑ E. rustdl misses it, and says so (`universal_role_ordinary`).
    ("top", RB, "SubClassOf(ObjectSomeValuesFrom(owl:topObjectProperty :B) :E)", Refused("owl:topObjectProperty"), Nothing),
    ("top_below", RB, "SubObjectPropertyOf(owl:topObjectProperty :r)", Refused("owl:topObjectProperty"), Nothing),
    ("top_equivalent", RB, "EquivalentObjectProperties(owl:topObjectProperty :s)", Refused("owl:topObjectProperty"), Nothing),
    ("top_inside", "SubClassOf(:A ObjectSomeValuesFrom(owl:topObjectProperty :B))", "", Refused("owl:topObjectProperty"), Nothing),
    ("top_data", RB, "SubDataPropertyOf(:d owl:topDataProperty)", Refused("owl:topDataProperty"), Nothing),
    // Who reads a role above reads the ones below.
    ("super_role", RB, "SubObjectPropertyOf(:r :s) SubObjectPropertyOf(:s :t) ObjectPropertyDomain(:t :E)", Read, Sub("A", "E")),
    ("sub_role", RB, "SubObjectPropertyOf(:s :r) ObjectPropertyDomain(:s :E)", LeftOut(1), Nothing),
    ("chain_first", RB, "SubClassOf(:B ObjectSomeValuesFrom(:s :C)) SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) SubClassOf(ObjectSomeValuesFrom(:t :C) :E)", Read, Sub("A", "E")),
    ("chain_middle", "SubClassOf(:B ObjectSomeValuesFrom(:r :C))", "SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubClassOf(:C ObjectSomeValuesFrom(:q :D)) SubObjectPropertyOf(ObjectPropertyChain(:p :r :q) :t) SubClassOf(ObjectSomeValuesFrom(:t :D) :E)", Read, Sub("A", "E")),
    ("chain_last", "SubClassOf(:B ObjectSomeValuesFrom(:r :C))", "SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubObjectPropertyOf(ObjectPropertyChain(:p :r) :t) SubClassOf(ObjectSomeValuesFrom(:t :C) :E)", Read, Sub("A", "E")),
    ("chain_partly_read", "SubClassOf(:B ObjectSomeValuesFrom(:r :C))", "SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubObjectPropertyOf(ObjectPropertyChain(:p :r) :t) ObjectPropertyDomain(:p :E)", LeftOut(1), Nothing),
    ("inverse", RB, "InverseObjectProperties(:r :q) SubClassOf(ObjectSomeValuesFrom(:q :A) :E)", Read, Nothing),
    ("inverse_other_side", "SubClassOf(:A ObjectSomeValuesFrom(:q :B))", "InverseObjectProperties(:r :q) SubClassOf(:B ObjectAllValuesFrom(:r :E))", Read, Sub("A", "E")),
    ("inverse_expression", RB, "SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :E))", Read, Sub("A", "E")),
    ("equivalent", RB, "EquivalentObjectProperties(:r :s) ObjectPropertyDomain(:s :E)", Read, Sub("A", "E")),
    ("equivalent_third", RB, "EquivalentObjectProperties(:r :s :t) ObjectPropertyDomain(:t :E)", Read, Sub("A", "E")),
    ("also_data", RB, "SubClassOf(:E DataSomeValuesFrom(:r xsd:string))", Read, Nothing),
    // Whole kinds of axioms.
    // HermiT misses this one as written, and finds it with a name for the class of the key.
    ("key", ALL, "SubClassOf(owl:Thing :A) HasKey(ObjectSomeValuesFrom(:r owl:Thing) () (:d)) DataPropertyAssertion(:d :a \"x\") DataPropertyAssertion(:d :b \"x\") DifferentIndividuals(:a :b)", Refused("key"), Nothing),
    ("rule", RB, "DLSafeRule(Body(ClassAtom(:A Variable(:x))) Head(ClassAtom(:E Variable(:x))))", Refused("rule"), Nothing),
    ("import", RB, "", Refused("import"), Nothing),
    ("data_count", RB, "SubClassOf(:B DataMaxCardinality(2 :d xsd:integer)) SubClassOf(:B DataSomeValuesFrom(:d xsd:integer))", Refused("data cardinality"), Nothing),
    ("data_count_least", RB, "SubClassOf(:B DataMinCardinality(2 :d xsd:integer)) SubClassOf(DataSomeValuesFrom(:d rdfs:Literal) :E)", Refused("data cardinality"), Nothing),
    ("data_count_plain", RB, "SubClassOf(:B DataMaxCardinality(2 :d)) SubClassOf(:B DataSomeValuesFrom(:d xsd:integer))", NotEl(1), Nothing),
    // The axioms to leave out.
    ("thing_left", "SubClassOf(owl:Thing ObjectSomeValuesFrom(:r :B))", "SubClassOf(:B owl:Nothing)", Read, Inconsistent),
    ("nothing_left", "SubClassOf(owl:Nothing ObjectSomeValuesFrom(:r :B))", "", Read, Nothing),
    ("complex_left", "SubClassOf(ObjectIntersectionOf(:A :C) ObjectSomeValuesFrom(:r :B))", "", Read, Nothing),
    ("two_names", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B :C)))", "DisjointClasses(:B :C)", Read, Empty("A")),
    ("two_names_nested", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectIntersectionOf(:C ObjectSomeValuesFrom(:s :D)))))", "DisjointClasses(:B :C)", Read, Empty("A")),
    ("same_name_twice", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectIntersectionOf(ObjectSomeValuesFrom(:s :D) :B))))", "", LeftOut(1), Nothing),
    ("thing_and_name", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(owl:Thing :B)))", "", Read, Nothing),
    ("name_and_individual", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectOneOf(:a))))", "ClassAssertion(ObjectComplementOf(:B) :a)", Refused(INDIVIDUAL), Empty("A")),
    ("name_and_individual_nested", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectIntersectionOf(ObjectOneOf(:a) ObjectSomeValuesFrom(:s :D)))))", "ClassAssertion(ObjectComplementOf(:B) :a)", Refused(INDIVIDUAL), Empty("A")),
    ("two_individuals", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(ObjectOneOf(:a) ObjectOneOf(:b))))", "DifferentIndividuals(:a :b)", Refused(INDIVIDUAL), Empty("A")),
    ("individual_alone", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectOneOf(:a :b))) SubClassOf(:C ObjectHasValue(:r :a))", "", LeftOut(2), Nothing),
    ("anonymous", "SubClassOf(:A ObjectHasValue(:r _:x))", "", Refused(INDIVIDUAL), Nothing),
    ("nested", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:s ObjectIntersectionOf(:B ObjectHasValue(:r :a)))))", "", LeftOut(1), Nothing),
    ("nested_role_read", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:s :B)))", "SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:s) ObjectComplementOf(ObjectSomeValuesFrom(:s owl:Thing))))", Read, Empty("A")),
    ("at_least", "SubClassOf(:A ObjectMinCardinality(1 :r :B))", "", Read, Nothing),
    ("union", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectUnionOf(:B :C)))", "SubClassOf(:B owl:Nothing) SubClassOf(:C owl:Nothing)", Read, Empty("A")),
    ("nothing_filler", "SubClassOf(:A ObjectSomeValuesFrom(:r owl:Nothing))", "", Read, Empty("A")),
    // Empty fillers.
    ("empty", RB, "SubClassOf(:B owl:Nothing) SubClassOf(:Y :A)", FullRun(1), Empty("Y")),
    ("empty_round", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B ObjectSomeValuesFrom(:s :A)) SubClassOf(:X ObjectSomeValuesFrom(:r :B))", "SubClassOf(:A ObjectIntersectionOf(:E :F)) DisjointClasses(:E :F)", PutBack(1, 2), Empty("X")),
    ("empty_nested", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:C ObjectSomeValuesFrom(:s :B))))", "SubClassOf(:B owl:Nothing)", FullRun(1), Empty("A")),
    ("empty_both", RB, "SubClassOf(:A owl:Nothing) SubClassOf(:B owl:Nothing)", LeftOut(1), Empty("A")),
    ("empty_filler_of_one", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:C ObjectSomeValuesFrom(:r :B))", "SubClassOf(:A owl:Nothing) SubClassOf(:B owl:Nothing)", PutBack(1, 1), Empty("C")),
    // The others can stay out. What follows from the first ones found goes back with them.
    ("back_one", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:C ObjectSomeValuesFrom(:r :D))", "SubClassOf(:B owl:Nothing) SubClassOf(:Y :A)", PutBack(1, 1), Empty("Y")),
    ("back_chain", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:E ObjectSomeValuesFrom(:s :F)) SubClassOf(:G ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:s :E))) SubClassOf(:C ObjectSomeValuesFrom(:r :D))", "SubClassOf(:B owl:Nothing) SubClassOf(:F :A)", PutBack(1, 3), Empty("G")),
    ("back_annotated", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(Annotation(rdfs:comment \"x\") :A ObjectSomeValuesFrom(:r :B)) SubClassOf(:C ObjectSomeValuesFrom(:r :D))", "SubClassOf(:B owl:Nothing)", PutBack(1, 1), Empty("A")),
    // `H` is empty only by what the saturation makes of the axiom that is back.
    ("back_twice", "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:G ObjectSomeValuesFrom(:s :H)) SubClassOf(:C ObjectSomeValuesFrom(:r :D))", "SubClassOf(:B owl:Nothing) SubClassOf(:H ObjectSomeValuesFrom(:p :A)) SubClassOf(ObjectSomeValuesFrom(:p :P) :Q)", PutBack(1, 2), Empty("G")),
    // Back, it would be a class axiom that names an individual.
    ("back_individual", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectHasValue(:r :a)))) SubClassOf(:C ObjectSomeValuesFrom(:r :D))", "SubClassOf(:B owl:Nothing)", FullRun(2), Empty("A")),
    ("inconsistent", RB, "ClassAssertion(:C :a) SubClassOf(:C owl:Nothing)", LeftOut(1), Inconsistent),
    ("inconsistent_top", RB, "SubClassOf(owl:Thing :B) SubClassOf(:B owl:Nothing)", LeftOut(1), Inconsistent),
    ("inconsistent_and_empty", RB, "ClassAssertion(:B :a) SubClassOf(:B owl:Nothing)", FullRun(1), Inconsistent),
    // What stays must be in the EL fragment, assertions aside.
    ("el", RB, "SubClassOf(ObjectSomeValuesFrom(:s ObjectIntersectionOf(:B :E)) :F) TransitiveObjectProperty(:s) ClassAssertion(:A :a)", LeftOut(1), Nothing),
    ("el_with_other_assertions", RB, "ClassAssertion(ObjectUnionOf(:A :B) :a) ClassAssertion(ObjectComplementOf(:E) :a)", LeftOut(1), Nothing),
    ("not_el_union", RB, "ClassAssertion(:A :a) SubClassOf(:Y ObjectUnionOf(:A :Z))", NotEl(1), Nothing),
    ("not_el_functional", RB, "SubClassOf(:B ObjectSomeValuesFrom(:s :F)) SubClassOf(:B ObjectSomeValuesFrom(:s :G)) DisjointClasses(:F :G) FunctionalObjectProperty(:s)", NotEl(1), Empty("A")),
    ("not_el_inverse", RB, "SubClassOf(:B ObjectSomeValuesFrom(:s :F)) SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:s) :B) owl:Nothing)", NotEl(1), Empty("A")),
    // EL, and `B` is empty, but only by cases that no saturation step makes. Classified whole:
    // the consistency check of the whole finds it, so the reduced run would lose it.
    ("case_split", RB, "ClassAssertion(:A :a) SubClassOf(:B DataSomeValuesFrom(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))) SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"0\"^^xsd:integer)) :X) SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer)) :X) DisjointClasses(:B :X)", NotEl(1), Nothing),
    // Reserved names are not reported as empty.
    ("reserved_data_key", "SubClassOf(:A ObjectSomeValuesFrom(:r <urn:rustdl-dkey:x>))", "SubClassOf(<urn:rustdl-dkey:x> owl:Nothing)", Refused(RESERVED), Empty("A")),
    ("reserved_rule", "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(<urn:rustdl-rule:x> ObjectSomeValuesFrom(:s :B))))", "SubClassOf(<urn:rustdl-rule:x> owl:Nothing)", Refused(RESERVED), Empty("A")),
];

fn body_of(&(name, out, rest, ..): &Case) -> String {
    let import = if name == "import" {
        "Import(<urn:x>)\n"
    } else {
        ""
    };
    format!("{import}{out}\n{rest}")
}

/// Whether the axioms of a case became what the table says, with or without the shared model.
fn as_expected(expect: Expect, u: &UnreadStats, model: bool) -> bool {
    let why = u.not_used.as_deref();
    match expect {
        LeftOut(n) => u.left_out == n && u.put_back == 0 && !u.full_run && why.is_none(),
        PutBack(n, back) => u.left_out == n && u.put_back == back && !u.full_run && why.is_none(),
        FullRun(n) => u.left_out == n && u.full_run && why.is_none(),
        // Whether the model is made and has the members does not depend on the row.
        NotEl(n) if model => {
            u.left_out + u.put_back == n && why.is_none()
                || why.is_some_and(|w| w == NOT_EL || w.starts_with(NO_CHECKER))
        }
        NotEl(_) => u.left_out == 0 && why == Some(NOT_EL),
        Read => {
            let few = ["too few existentials", "too few unread existentials"];
            u.left_out == 0 && few.contains(&why.unwrap_or_default())
        }
        Refused(words) => u.left_out == 0 && why.is_some_and(|w| w.contains(words)),
    }
}

#[test]
fn every_row_of_the_tables() {
    let mut wrong = Vec::new();
    for case in CASES {
        let &(name, _, _, expect, entails) = case;
        let body = body_of(case);
        let full = classify(&body, &[OFF]);
        assert!(full.stats().unread.is_none(), "{name}: the flag is off");
        if !holds(&full, entails) {
            wrong.push(format!("{name}: {entails:?} is missed with the flag off"));
        }
        for model in [false, true] {
            if model && matches!(expect, Read | Refused(_)) {
                continue;
            }
            let c = classify(&body, &[ON, ANY, if model { MODEL } else { NO_MODEL }]);
            let u = unread(&c);
            if !as_expected(expect, &u, model) {
                wrong.push(format!("{name}, {model}: expected {expect:?}, got {u:?}"));
            }
            let (off, on) = (answers(&full), answers(&c));
            if off != on {
                wrong.push(format!("{name}, {model}: other answers\n{off:?}\n{on:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Outside the EL fragment the result stands if checked models have all members that are needed.
#[test]
fn a_checked_model_shows_the_members() {
    let run = |body: &str| {
        let c = classify(body, &[ON, ANY, MODEL]);
        let u = unread(&c);
        assert_eq!(u.not_used, None, "{body}");
        assert_eq!(answers(&c), answers(&classify(body, &[OFF])), "{body}");
        (u.left_out, u.full_run)
    };
    let union = "SubClassOf(:Y ObjectUnionOf(:A :Z))";
    // The run on the whole ontology proves the consistency by a search, the other by the model.
    let proved = format!(
        "{RB} ClassAssertion(:A :a) {union} SubClassOf(:B ObjectUnionOf(:G :H)) \
         SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:s) :G)) \
         SubClassOf(:B ObjectSomeValuesFrom(:s :B)) SubClassOf(:B ObjectMaxCardinality(2 :s))"
    );
    assert_eq!(run(&proved), (1, false));
    for vars in [&[OFF][..], &[ON, ANY, MODEL]] {
        let stats = classify(&proved, vars).stats();
        assert!(!stats.relies_on_trusted_consistency && !stats.consistency_undetermined);
    }
    let two = format!("{RB} SubClassOf(:C ObjectSomeValuesFrom(:r :D)) {union}");
    assert_eq!(run(&two), (2, false));
    assert_eq!(run(&format!("{two} ClassAssertion(:A :a)")), (2, false));
    // One of the two has no member, which the saturation or a search finds. Its axiom goes back.
    assert_eq!(
        run(&format!("{two} SubClassOf(:D owl:Nothing)")),
        (1, false)
    );
    let searched =
        "SubClassOf(:D ObjectUnionOf(:E :F)) DisjointClasses(:D :E) DisjointClasses(:D :F)";
    assert_eq!(run(&format!("{two} {searched}")), (1, false));
    // Without its contexts for inverses the saturation does not find this one. The proof that
    // follows a clash in the construction of the models does.
    let proved = "SubClassOf(:D ObjectSomeValuesFrom(:s :F)) DisjointClasses(:D :G) \
         SubClassOf(:F ObjectAllValuesFrom(ObjectInverseOf(:s) :G))";
    let c = classify(
        &format!("{two} {proved}"),
        &[ON, ANY, MODEL, ("RUSTDL_SAT_INVERSE", "0")],
    );
    let u = unread(&c);
    assert_eq!((u.left_out, u.put_back, u.full_run), (1, 1, false));
    assert!(c.unsatisfiable_classes().contains(&iri("C").as_str()));
    // Nor has the class that needs it.
    let both = "SubClassOf(:C owl:Nothing) SubClassOf(:D owl:Nothing)";
    assert_eq!(run(&format!("{two} {both}")), (2, false));
}

/// `n` pigeons in seven places: `P{i}_{j}` says that pigeon `i` is in place `j`, and `of` makes an
/// axiom from "pigeon `i` is in some place". For more than seven no element fits.
fn pigeons(n: usize, of: impl Fn(&str) -> String) -> String {
    let unions = (0..n).map(|i| {
        let places: Vec<String> = (0..7).map(|j| format!(":P{i}_{j}")).collect();
        of(&format!("ObjectUnionOf({})", places.join(" ")))
    });
    let apart = (0..7).map(|j| {
        let same: Vec<String> = (0..n).map(|i| format!(":P{i}_{j}")).collect();
        format!("DisjointClasses({})", same.join(" "))
    });
    unions.chain(apart).collect::<Vec<_>>().join("\n")
}

const SPLIT: &str = "SubClassOf(:B DataAllValuesFrom(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))) \
    SubClassOf(:B DataSomeValuesFrom(:d rdfs:Literal)) \
    SubClassOf(ObjectIntersectionOf(:B DataSomeValuesFrom(:d DataOneOf(\"0\"^^xsd:integer))) owl:Nothing) \
    SubClassOf(ObjectIntersectionOf(:B DataSomeValuesFrom(:d DataOneOf(\"1\"^^xsd:integer))) owl:Nothing)";

/// `B` is empty, which only a search finds, or a search that a short limit cuts. The consistency
/// check of the whole ontology may find it (or say that it did not finish) where a probe of `B` in
/// the reduced one does not. So nothing may be left out, whatever the limit.
#[test]
fn an_empty_filler_that_needs_a_search_keeps_all_axioms() {
    let asserted = format!("{RB} ClassAssertion(:A :a) SubClassOf(:Y ObjectUnionOf(:A :Z))");
    let top = format!("{RB} SubClassOf(owl:Thing :A)");
    let of_b = pigeons(8, |places| format!("SubClassOf(:B {places})"));
    let counted = "SubClassOf(:B DataAllValuesFrom(:d DataOneOf(\"0\"^^xsd:integer \"1\"^^xsd:integer))) \
                   SubClassOf(:B DataMinCardinality(3 :d))";
    for (name, body) in [
        ("cases_split", format!("{asserted} {SPLIT}")),
        ("cases_min", format!("{asserted} {counted}")),
        ("split_top", format!("{top} {SPLIT}")),
        ("php", format!("{asserted} {of_b}")),
        ("php_top", format!("{top} {of_b}")),
    ] {
        let onto = parse(&body);
        for ms in [1, 5] {
            let c = with_env(&[ON, ANY, NO_MODEL], || {
                classify_with_budget(&onto, Some(Duration::from_millis(ms)), None).unwrap()
            });
            let u = unread(&c);
            assert_eq!(
                (u.left_out, u.not_used.as_deref()),
                (0, Some(NOT_EL)),
                "{name} {ms}"
            );
            let c = with_env(&[ON, ANY, MODEL], || {
                classify_with_budget(&onto, Some(Duration::from_millis(ms)), None).unwrap()
            });
            let u = unread(&c);
            assert!(u.full_run || u.not_used.is_some(), "{name} {ms} {u:?}");
        }
    }
    let split = format!("{asserted} {SPLIT}");
    assert!(classify(&split, &[OFF]).stats().inconsistent);
    assert!(classify(&split, &[ON, ANY, MODEL]).stats().inconsistent);
}

/// The consistency of what stays is undetermined, so the whole ontology is classified: its
/// check has other axioms, and may end. But a checked model decides it.
#[test]
fn an_undetermined_consistency_takes_the_full_run() {
    let hard = pigeons(7, |places| format!("ClassAssertion({places} :a)"));
    // One axiom with 45,000 clauses: without it a fast machine ends the check in 1 ms.
    let wide: Vec<String> = (0..300).map(|i| format!(":V{i}")).collect();
    let wide = format!("DisjointClasses({})", wide.join(" "));
    let body = format!("{RB} ClassAssertion(:A :b) {hard} {wide}");
    // No time for the check, and no later probe: a fast machine ends that in its 200 ms.
    let short = ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "1");
    let no_probe = ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0");
    let off = classify(&body, &[OFF, NO_MODEL, short, no_probe]).stats();
    assert!(off.consistency_undetermined);
    let c = classify(&body, &[ON, ANY, NO_MODEL, short, no_probe]);
    let u = unread(&c);
    assert_eq!((u.left_out, u.full_run), (1, true));
    let why = u.full_run_reason.as_deref();
    assert_eq!(why, Some("the consistency of the rest is undetermined"));
    assert!(c.stats().consistency_undetermined);

    let union = format!("{body} SubClassOf(:Y ObjectUnionOf(:A :Z))");
    let off = classify(&union, &[OFF, MODEL, short, no_probe]).stats();
    assert!(off.consistency_undetermined);
    let c = classify(&union, &[ON, ANY, MODEL, short, no_probe]);
    let u = unread(&c);
    assert_eq!((u.left_out, u.full_run), (1, false));
    let on = c.stats();
    assert!(!on.inconsistent && !on.consistency_undetermined);
    assert!(!on.relies_on_trusted_consistency);
}

/// Why the whole ontology was classified.
fn reason(body: &str, vars: &[(&str, &str)]) -> String {
    let u = unread(&classify(body, &[&[ON, ANY], vars].concat()));
    assert!(u.full_run && u.not_used.is_none(), "{u:?}");
    u.full_run_reason.expect("a reason")
}

/// A limit that cuts the saturation leaves a partial closure, which shows no class to have members.
/// The check of the consistency, which would be undetermined as well, is off.
#[test]
fn a_run_that_was_cut_does_not_count() {
    use std::fmt::Write;
    let body = (0..2000).fold(String::new(), |mut s, i| {
        writeln!(
            s,
            "SubClassOf(:X{i} :X{}) SubClassOf(:X{i} ObjectSomeValuesFrom(:r :Y))",
            i + 1
        )
        .unwrap();
        s
    });
    let vars = [
        ("RUSTDL_AGGREGATE_DEADLINE_MS", "1"),
        ("RUSTDL_HARD_GLOBAL_DEADLINE", "1"),
        ("RUSTDL_CLASSIFY_INCONSISTENCY", "0"),
    ];
    assert_eq!(reason(&body, &vars), "a limit cut the run");
}

/// Each round finds one class empty that the round before could not know of, since an axiom that
/// stays leads to it. More than three are not made.
#[test]
fn axioms_are_put_back_three_times() {
    use std::fmt::Write;
    let levels = |n: usize| {
        let mut body = "SubClassOf(:X ObjectSomeValuesFrom(:r :Y)) SubClassOf(:B0 owl:Nothing)\n\
             SubClassOf(ObjectSomeValuesFrom(:p :P) :Q)\n"
            .to_owned();
        for i in 0..n {
            let j = i + 1;
            writeln!(
                body,
                "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :B{i})) SubClassOf(:B{j} ObjectSomeValuesFrom(:p :A{i}))"
            )
            .unwrap();
        }
        body
    };
    let c = classify(&levels(3), &[ON, ANY]);
    let u = unread(&c);
    assert_eq!((u.left_out, u.put_back, u.full_run), (1, 3, false));
    assert!(c.unsatisfiable_classes().contains(&iri("B3").as_str()));
    assert_eq!(
        reason(&levels(4), &[]),
        "a class that is referred to is empty, after 3 rounds"
    );
}

/// What follows from an axiom that is put back through others that are left out needs no round of
/// its own, however long the chain is.
#[test]
fn a_chain_is_put_back_at_once() {
    let chain: Vec<String> = (0..9)
        .map(|i| {
            let j = i + 1;
            format!(" SubClassOf(:A{j} ObjectSomeValuesFrom(:r :B{i})) SubClassOf(:B{j} :A{j})")
        })
        .collect();
    let body = format!(
        "SubClassOf(:X ObjectSomeValuesFrom(:r :Y)) SubClassOf(:B0 owl:Nothing) {}",
        chain.concat()
    );
    let c = classify(&body, &[ON, ANY]);
    let u = unread(&c);
    assert_eq!((u.left_out, u.put_back, u.full_run), (1, 9, false));
    assert!(c.unsatisfiable_classes().contains(&iri("B9").as_str()));
}

/// What can make an axiom stay out for good, once its class is known to be empty.
#[test]
fn what_cannot_be_put_back_takes_the_full_run() {
    let other = "SubClassOf(:C ObjectSomeValuesFrom(:q :D)) SubClassOf(:B owl:Nothing)";
    // It would be a class axiom that names an individual.
    let value =
        "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectHasValue(:r :a))))";
    assert_eq!(
        reason(&format!("{value} {other}"), &[]),
        "a class that is referred to is empty: its axiom names an individual"
    );
    // With it `r` is used, so the axiom about `r` takes the ontology out of the EL fragment. Now a model
    // is needed, and the checker does not know the data domain.
    let symmetric = format!("{RB} {other} SymmetricObjectProperty(:r) DataPropertyDomain(:d :E)");
    assert_eq!(
        reason(&symmetric, &[MODEL]),
        format!("{NO_CHECKER}unsupported: DataPropertyDomain")
    );
}

/// The thresholds hold for what is left.
#[test]
fn too_few_axioms_left_take_the_full_run() {
    let body =
        format!("{RB} SubClassOf(:C ObjectSomeValuesFrom(:r :D)) SubClassOf(:B owl:Nothing)");
    let few = reason(&body, &[("RUSTDL_UNREAD_ROLES_MIN", "2")]);
    assert_eq!(
        few,
        "a class that is referred to is empty: too few unread existentials"
    );
}

/// The checker of the models does not know data domains. That is seen before the saturation.
#[test]
fn what_the_checker_refuses_is_refused_at_once() {
    let body = format!("{RB} SubClassOf(:Y ObjectUnionOf(:A :Z)) DataPropertyDomain(:d :E)");
    let u = unread(&classify(&body, &[ON, ANY, MODEL]));
    assert_eq!((u.left_out, u.full_run), (0, false));
    assert_eq!(
        u.not_used,
        Some(format!("{NO_CHECKER}unsupported: DataPropertyDomain"))
    );
}

/// `B` has no member in the models, and no proof that it is empty: too many cases for both.
#[test]
fn a_member_that_is_not_shown_takes_the_full_run() {
    let hard = pigeons(8, |places| format!("SubClassOf(:B {places})"));
    let why = reason(
        &format!("{RB} {hard}"),
        &[MODEL, ("RUSTDL_SHARED_MODEL_MAX_MS", "1")],
    );
    assert!(
        why.contains("not shown to have a member") || why.contains("no checked model was made"),
        "{why}"
    );
}

/// The left-out axiom lets a consistency wedge block, and then the main tableau is asked. Without it
/// the same is done, so the consistency is proved as well.
#[test]
fn the_consistency_is_proved_where_the_whole_one_proves_it() {
    let body = "SubClassOf(:C2 ObjectSomeValuesFrom(:u :C0))\n\
         SubClassOf(:C3 ObjectSomeValuesFrom(:t ObjectIntersectionOf(:C1 ObjectSomeValuesFrom(:t :C0))))\n\
         SubClassOf(ObjectIntersectionOf(:C0 ObjectSomeValuesFrom(:s owl:Thing)) :C0)\n\
         ClassAssertion(ObjectSomeValuesFrom(:s :C3) :a) ClassAssertion(ObjectComplementOf(:C4) :b)\n\
         ClassAssertion(ObjectSomeValuesFrom(:s :C4) :c) ClassAssertion(ObjectAllValuesFrom(:s :C3) :c)\n\
         ObjectPropertyDomain(:s :C0)";
    for vars in [&[OFF, NO_MODEL][..], &[ON, ANY, NO_MODEL]] {
        let stats = classify(body, vars).stats();
        assert!(!stats.relies_on_trusted_consistency, "{vars:?}");
        assert!(!stats.consistency_undetermined);
    }
    // Not where the flag for that check is off.
    let unchecked = ("RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS", "0");
    for vars in [&[OFF, unchecked][..], &[ON, ANY, unchecked]] {
        assert!(classify(body, vars).stats().relies_on_trusted_consistency);
    }
}

/// The only inverse is in a left-out axiom. With it the main tableau blocks anywhere, also under a
/// deadline (#664), and the rest is checked in the same way. Else its chains grow until the time is up.
#[test]
fn a_left_out_inverse_does_not_change_how_the_rest_is_blocked() {
    let body = "SubClassOf(:C8 ObjectSomeValuesFrom(ObjectInverseOf(:v) :C8))
        SubClassOf(:C2 ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:t :C6)))
        SubClassOf(ObjectSomeValuesFrom(:t :C6) ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:t :C7)))
        EquivalentClasses(:C6 ObjectIntersectionOf(:C8 ObjectSomeValuesFrom(:t :C5)))
        SubClassOf(owl:Thing :C2) ClassAssertion(:C5 :c)";
    for vars in [&[OFF, NO_MODEL][..], &[ON, ANY, NO_MODEL]] {
        let c = classify(body, vars);
        assert!(!c.stats().relies_on_trusted_consistency, "{vars:?}");
        assert!(!c.stats().consistency_undetermined);
    }
}

/// What the wedge decides once for the whole ontology, and an axiom with an unread role could change:
/// with an inverse role that a `≤` counts backwards, no individual may block; and a name that is a data
/// and an object property leads to values only by its range. Both make the role a read one.
#[test]
fn what_changes_the_wedge_as_a_whole_is_read() {
    let inverse =
        "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B)) ClassAssertion(:E :a)";
    for (reader, left) in [
        ("", 1),
        ("ClassAssertion(ObjectMaxCardinality(1 :s) :a)", 1),
        ("ClassAssertion(ObjectMaxCardinality(1 :r) :a)", 0),
        (
            "SubObjectPropertyOf(:r :s) ClassAssertion(ObjectMaxCardinality(1 :s) :a)",
            0,
        ),
        ("DataPropertyAssertion(:r :a \"1\")", 0),
    ] {
        let u = unread(&classify(&format!("{inverse} {reader}"), &[ON, ANY]));
        assert_eq!(u.left_out, left, "{reader}");
    }
}

/// A left-out axiom that no element of the wedge's model needs changes nothing there, so the
/// consistency is trusted as in the whole ontology and the main tableau is not asked.
#[test]
fn the_consistency_is_checked_only_where_a_left_out_axiom_applies() {
    for (fact, trusted) in [
        ("ClassAssertion(:E :a)", true),
        ("ClassAssertion(:A :a)", false),
    ] {
        for (other, trusted) in [
            ("", trusted),
            // `A` holds only of a successor, or by way of another class.
            (
                "SubClassOf(:E ObjectSomeValuesFrom(:s :A)) \
                 SubClassOf(ObjectSomeValuesFrom(:s :A) :D)",
                false,
            ),
            ("ClassAssertion(:E :b) ClassAssertion(:A :z)", false),
            ("SubClassOf(:E :F) SubClassOf(:F :A)", false),
            // Individuals in what was left out: always checked.
            ("SubClassOf(:G ObjectHasValue(:r :b))", false),
        ] {
            let c = classify(&format!("{RB} {fact} {other}"), &[ON, ANY, NO_MODEL]);
            assert!(!unread(&c).full_run);
            let found = c.stats().relies_on_trusted_consistency;
            assert_eq!(found, trusted, "{fact} {other}");
        }
    }
    let off = classify(&format!("{RB} ClassAssertion(:E :a)"), &[OFF, NO_MODEL]);
    assert!(off.stats().relies_on_trusted_consistency);
}

/// With a model of every axiom nothing rests on the wedge, so its gaps are not reported.
#[test]
fn a_model_clears_the_gaps_of_the_wedge() {
    let body = format!(
        "{RB} DisjointUnion(:E :F ObjectSomeValuesFrom(:s :G)) ClassAssertion(:E :b) \
         SubClassOf(:Y ObjectUnionOf(:A :Z))"
    );
    // The axiom is encoded by default.
    let defer = ("RUSTDL_CLAUSIFY_COMPLEX_DISJOINT", "0");
    let off = classify(&body, &[OFF, MODEL, defer]).stats();
    assert!(off.relies_on_trusted_consistency);
    assert_eq!(off.consistency_wedge_clauses_deferred, 1);
    let c = classify(&body, &[ON, ANY, MODEL, defer]);
    assert!(!unread(&c).full_run && unread(&c).left_out == 1);
    let on = c.stats();
    assert!(!on.relies_on_trusted_consistency);
    assert_eq!(on.consistency_wedge_clauses_deferred, 0);
}

/// What stays is pure EL, but another flag keeps the saturation from answering alone.
#[test]
fn only_an_answer_of_the_saturation_counts() {
    let off = ("RUSTDL_CLASSIFY_TBOX_FRAGMENT", "0");
    for model in [MODEL, NO_MODEL] {
        let c = classify(
            &format!("{RB} ClassAssertion(:A :a)"),
            &[ON, ANY, model, off],
        );
        let why = unread(&c).full_run_reason;
        assert_eq!(why.as_deref(), Some("the saturation did not answer alone"));
    }
}

/// Without the label heuristic no model is made, and with functional roles nobody asks for one.
#[test]
fn no_model_no_reduction() {
    let union = format!("{RB} SubClassOf(:Y ObjectUnionOf(:A :Z))");
    let c = classify(&union, &[ON, ANY, MODEL, ("RUSTDL_LABEL_HEURISTIC", "0")]);
    let why = unread(&c).full_run_reason;
    assert_eq!(why.as_deref(), Some("no checked model was asked for"));
    let functional =
        format!("{RB} SubClassOf(:B ObjectSomeValuesFrom(:s :F)) FunctionalObjectProperty(:s)");
    let c = classify(&functional, &[ON, ANY, MODEL]);
    assert_eq!(unread(&c).not_used.as_deref(), Some(NOT_EL));
}

/// The cases as files, for another reasoner: `UNREAD_CASES_DIR` gets `NAME.ofn` and, without the
/// axioms to leave out, `NAME.k.ofn`.
#[test]
#[ignore = "writes files"]
fn write_the_cases() {
    let dir = std::path::PathBuf::from(std::env::var_os("UNREAD_CASES_DIR").unwrap());
    let head = "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\nOntology(<http://t/x>\n";
    for &(name, out, rest, _, entails) in CASES {
        std::fs::write(
            dir.join(format!("{name}.ofn")),
            format!("{head}{out}\n{rest}\n)\n"),
        )
        .unwrap();
        std::fs::write(
            dir.join(format!("{name}.k.ofn")),
            format!("{head}{rest}\n)\n"),
        )
        .unwrap();
        println!("CASE {name} {entails:?}");
    }
}

/// The guarantee is that of the reduced ontology, and can hold where the whole one has none.
#[test]
fn the_guarantee_covers_the_whole_ontology() {
    let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B :C)\n";
    let c = classify(body, &[ON, ANY]);
    assert_eq!(unread(&c).left_out, 1);
    assert!(c.completeness_guaranteed());
    // Nothing is said about a model where the flag for it is off.
    assert!(c.stats().shared_model.is_some());
    let without = classify(body, &[ON, ANY, NO_MODEL]).stats();
    assert!(without.unread.is_some_and(|u| u.left_out == 1) && without.shared_model.is_none());

    let body = "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B)) SubClassOf(:B :C)\n\
                SubClassOf(:A ObjectHasValue(:r :a))";
    assert!(!classify(body, &[OFF]).completeness_guaranteed());
    let c = classify(body, &[ON, ANY]);
    assert_eq!(unread(&c).left_out, 2);
    assert!(c.completeness_guaranteed());
}

#[test]
fn a_class_of_a_left_out_axiom_only_stays_in_the_taxonomy() {
    let c = classify(
        "SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B ObjectSomeValuesFrom(:r :C))))\n\
         SubClassOf(:X :Y)",
        &[ON, ANY],
    );
    assert_eq!(unread(&c).left_out, 1);
    let classes: BTreeSet<&str> = c.classes().iter().map(String::as_str).collect();
    let all = ["A", "B", "C", "X", "Y"].map(iri);
    assert_eq!(classes, all.iter().map(String::as_str).collect());
}

/// An axiom with two annotations is one axiom, and all its copies go.
#[test]
fn annotations_do_not_count() {
    let body = "SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
         SubClassOf(Annotation(rdfs:comment \"x\") :A ObjectSomeValuesFrom(:r :B))\n\
         SubClassOf(Annotation(Annotation(rdfs:comment \"z\") rdfs:comment \"y\") :A ObjectSomeValuesFrom(:r :B))\n\
         SubClassOf(:C ObjectSomeValuesFrom(:r :B))";
    let c = classify(body, &[ON, ("RUSTDL_UNREAD_ROLES_MIN", "2")]);
    assert_eq!(unread(&c).left_out, 2);
    let c = classify(body, &[ON, ("RUSTDL_UNREAD_ROLES_MIN", "3")]);
    assert_eq!(
        unread(&c).not_used.as_deref(),
        Some("too few unread existentials")
    );
}

/// On unless the value is `0`, as for the other settings that are on by default. That it is on
/// without one is in `flag_defaults.rs` and in `unread_roles_cli.rs` of `owl-dl-cli`.
#[test]
fn only_0_turns_it_off() {
    for value in ["", "1", "off"] {
        let c = classify(RB, &[("RUSTDL_UNREAD_ROLES", value), ANY]);
        assert_eq!(unread(&c).left_out, 1, "{value:?}");
    }
    assert!(classify(RB, &[OFF, ANY]).stats().unread.is_none());
}

#[test]
fn the_default_threshold_is_300() {
    use std::fmt::Write;
    let many = |n: usize| {
        (0..n).fold(String::new(), |mut s, i| {
            writeln!(s, "SubClassOf(:A{i} ObjectSomeValuesFrom(:r :B))").unwrap();
            s
        })
    };
    assert_eq!(unread(&classify(&many(300), &[ON])).left_out, 300);
    assert_eq!(unread(&classify(&many(299), &[ON])).left_out, 0);
}

#[test]
fn less_than_one_axiom_in_50_is_not_worth_it() {
    let with = |others: usize| {
        let others = (0..others).map(|i| format!("SubClassOf(:X{i} :Y)"));
        let all: Vec<String> = others.chain([RB.to_owned()]).collect();
        unread(&classify(&all.join("\n"), &[ON, ANY]))
    };
    // The identifier of the ontology counts too.
    assert_eq!(with(90).left_out, 1);
    let u = with(110);
    assert_eq!(u.left_out, 0);
    assert!(
        u.not_used
            .is_some_and(|why| why.contains("too small a part"))
    );
}

/// After a full run nothing of the first one is left but the note.
#[test]
fn the_signals_after_a_full_run_are_those_of_the_full_run() {
    // The axiom with the inverse takes the whole ontology out of the EL fragment.
    let body = "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B)) SubClassOf(:B owl:Nothing)\n\
                SubClassOf(:Y :A)";
    let full = classify(body, &[OFF]).stats();
    let c = classify(body, &[ON, ANY]);
    let on = c.stats();
    assert!(unread(&c).full_run);
    assert_eq!(on.fragment, full.fragment);
    assert_eq!(on.trusted_sat_refutations(), full.trusted_sat_refutations());
    assert_eq!(on.tableau_unsat_calls, full.tableau_unsat_calls);
    assert_eq!(on.wedge_sat_probe_hits, full.wedge_sat_probe_hits);
    assert_eq!(on.saturation_unsat_hits, full.saturation_unsat_hits);
    assert_eq!(on.timed_out_pairs, full.timed_out_pairs);
}

/// A second run would have less of the budget than the only one has with `=0`.
#[test]
fn a_global_budget_switches_it_off() {
    let onto = parse(RB);
    let budget = Some(Duration::from_secs(60));
    let c = with_env(&[ON, ANY], || {
        classify_with_budget(&onto, PAIR, budget).unwrap()
    });
    let u = unread(&c);
    assert_eq!(
        (u.left_out, u.not_used.as_deref()),
        (0, Some("a global time limit is set"))
    );
}

/// Only `classify_with_budget` leaves anything out.
#[test]
fn the_other_entry_points_keep_all_axioms() {
    let onto = parse(&format!("{RB}\nClassAssertion(:A :a)"));
    with_env(&[ON, ANY], || {
        let all = [
            owl_dl_reasoner::classify(&onto),
            owl_dl_reasoner::classify_n2(&onto),
            owl_dl_reasoner::classify_saturation_only(&onto),
            owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(10)),
        ];
        for c in all {
            assert!(c.unwrap().stats().unread.is_none());
        }
    });
}

/// `data_case_split_risk` is one of the signals that must not depend on the flag. Without the
/// refusal the first ontology loses it, as the axiom left out is what asks for a `B`.
#[test]
fn diagnostics_are_those_of_the_whole_ontology() {
    let bodies = [
        format!(
            "{RB} SubClassOf(:B DataMaxCardinality(2 :d xsd:integer)) SubClassOf(:B DataSomeValuesFrom(:d xsd:integer))"
        ),
        format!(
            "{RB} SubClassOf(:B DataMinCardinality(2 :d xsd:integer)) SubClassOf(DataSomeValuesFrom(:d rdfs:Literal) :E)"
        ),
        format!(
            "{RB} SubDataPropertyOf(:d owl:topDataProperty) DataPropertyRange(:d DataOneOf(\"1\"^^xsd:integer \"2\"^^xsd:integer))"
        ),
        format!("{RB} HasKey(:E () (:d)) DataPropertyAssertion(:d :a \"x\")"),
        format!("{RB} SubClassOf(:E DataSomeValuesFrom(:d xsd:gYear)) DisjointClasses(:E :E)"),
        format!("{RB} TransitiveObjectProperty(:t) FunctionalObjectProperty(:t)"),
        format!("{RB} SubClassOf(ObjectSomeValuesFrom(owl:topObjectProperty :E) :F)"),
    ];
    for body in &bodies {
        let (off, on) = (
            classify(body, &[OFF]).stats(),
            classify(body, &[ON, ANY]).stats(),
        );
        assert_eq!(off.dropped, on.dropped, "{body}");
        assert_eq!(
            off.universal_role_ordinary, on.universal_role_ordinary,
            "{body}"
        );
        assert_eq!(off.data_case_split_risk, on.data_case_split_risk, "{body}");
        assert_eq!(
            off.nonsimple_out_of_profile, on.nonsimple_out_of_profile,
            "{body}"
        );
        let same = |s: &owl_dl_reasoner::ClassificationStats| {
            let c = s.collapsed_operands;
            (c.axioms, c.vacuous, c.class_disjointness)
        };
        assert_eq!(same(&off), same(&on), "{body}");
    }
    assert!(classify(&bodies[0], &[OFF]).stats().data_case_split_risk);
    assert!(classify(&bodies[1], &[OFF]).stats().data_case_split_risk);
}

#[test]
fn a_deeply_nested_ontology_is_refused() {
    let mut deep = ":E".to_owned();
    for _ in 0..110 {
        deep = format!("ObjectSomeValuesFrom(:s {deep})");
    }
    let c = classify(&format!("{RB}\nSubClassOf(:C {deep})"), &[ON, ANY]);
    assert_eq!(
        unread(&c).not_used.as_deref(),
        Some("a class expression is nested too deeply")
    );
}
