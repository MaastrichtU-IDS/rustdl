//! #722: an unqualified `≤n p` limits the data values counted on `p`.
//!
//! `FunctionalDataProperty(p)` is `⊤ ⊑ ≤1 p`: a `Max` over `⊤`, which names no data range,
//! so the tableau's data count skipped it. A qualified `≥2 p.D` builds no successors (the
//! count owns it), so the object `≤1` never met it either, and `∃q.(≤1 p ⊓ ≥2 p.D)` was
//! satisfiable in every bucket. Each case is one ontology (a functional property is global)
//! with every demand under `∃q` or deeper, out of reach of `data_axioms`' told-only check.
//!
//! The verdict on `:A` is `HermiT`'s, and Konclude agrees on every case. `NEGATIVE` cases
//! come first: they must stay satisfiable, and fail if the limit is copied to a super-role
//! or a sub-role, counts one value too many, or reaches another property. Buckets: strings
//! (`DataOneOf` and `xsd:string`), integer, decimal, double, boolean and dateTime. The
//! `deps__n_*` cases (Fable's #729 review) put the limit or the demand behind independent
//! disjunctions, so a clash whose dependency set drops the limit's branch backjumps past
//! the choice that escapes it and reads `:A` unsatisfiable. The `*__p_eq_*`, `*__p_chain*` and
//! `*__p_diamond` cases put the limit on an equivalent, a two-level super-property, a
//! mid-chain property or the top of a diamond. Generated
//! by `~/rustdl/sweeps/bugfix/722/toplim/gen_test.py` from the probes in `toplim/can/`.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;

const A: &str = "http://ex.org/t#A";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://ex.org/t#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://ex.org/t>\n\
         Declaration(Class(:A)) Declaration(ObjectProperty(:q)) Declaration(ObjectProperty(:s))\n\
         Declaration(DataProperty(:p)) Declaration(DataProperty(:r)) \
         Declaration(DataProperty(:s2))\n{body}\n)\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0
}

/// `:A`'s satisfiability through `sat` and `classify`. A run a deadline cut (a slow debug
/// build under parallel tests) may miss, as `incomplete` says, but never add.
fn check(name: &str, body: &str, unsat: bool) {
    let o = onto(body);
    let (sat, q) = owl_dl_reasoner::is_class_satisfiable_with_stats(&o, A).unwrap();
    assert!(sat || unsat, "{name}: sat: FP unsat");
    assert!(!sat || !unsat || q.incomplete, "{name}: sat: missed unsat");
    let c = owl_dl_reasoner::classify(&o).unwrap();
    let got = c.is_subclass(A, NOTHING);
    let s = c.stats();
    let cut = s.timed_out_pairs > 0 || s.prep_timed_out || s.conversion_timed_out;
    assert!(!got || unsat, "{name}: classify: FP unsat");
    assert!(got || !unsat || cut, "{name}: classify: missed unsat");
}

#[test]
fn negatives_stay_satisfiable() {
    for (name, body) in NEGATIVE {
        check(name, body, false);
    }
}

#[test]
fn positives_are_unsatisfiable() {
    for (name, body) in POSITIVE {
        check(name, body, true);
    }
}

const NEGATIVE: &[(&str, &str)] = &[
    (
        "bool__n_fun_ge1",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p xsd:boolean)))",
    ),
    (
        "bool__n_funsub",
        "FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:boolean)))",
    ),
    (
        "bool__n_le2_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p xsd:boolean))))",
    ),
    (
        "bool__n_otherrole",
        "FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 xsd:boolean) DataMinCardinality(2 :p xsd:boolean))))",
    ),
    (
        "bool__n_sublimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p xsd:boolean))))",
    ),
    (
        "dbl__n_fun_ge1",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p xsd:double)))",
    ),
    (
        "dbl__n_funsub",
        "FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:double)))",
    ),
    (
        "dbl__n_le2_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p xsd:double))))",
    ),
    (
        "dbl__n_le3_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p xsd:double))))",
    ),
    (
        "dbl__n_otherrole",
        "FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 xsd:double) DataMinCardinality(2 :p xsd:double))))",
    ),
    (
        "dbl__n_sublimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p xsd:double))))",
    ),
    (
        "dec__n_fun_ge1",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal))))"#,
    ),
    (
        "dec__n_funsub",
        r#"FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal))))"#,
    ),
    (
        "dec__n_le2_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__n_le3_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__n_otherrole",
        r#"FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__n_sublimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "deps__n_bj_limit",
        r#"SubClassOf(:L DataMaxCardinality(1 :p)) SubClassOf(:A ObjectIntersectionOf(ObjectUnionOf(:L :M) ObjectUnionOf(:X1 :Y1) ObjectUnionOf(:X2 :Y2) DataMinCardinality(2 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "deps__n_bj_limit_all",
        r#"SubClassOf(:A ObjectIntersectionOf(ObjectUnionOf(:L :M) ObjectSomeValuesFrom(:q ObjectIntersectionOf(ObjectUnionOf(:X1 :Y1) ObjectUnionOf(:X2 :Y2) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))) ObjectUnionOf(ObjectComplementOf(:L) ObjectAllValuesFrom(:q DataMaxCardinality(1 :p)))))"#,
    ),
    (
        "deps__n_bj_limit_nested",
        r#"SubClassOf(:L DataMaxCardinality(1 :p)) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(ObjectUnionOf(:L :M) ObjectUnionOf(:X1 :Y1) ObjectUnionOf(:X2 :Y2) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "deps__n_bj_super",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:L DataMaxCardinality(1 :p)) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(ObjectUnionOf(:L :M) ObjectUnionOf(:X1 :Y1) ObjectUnionOf(:X2 :Y2) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "deps__n_bj_tighter",
        r#"SubClassOf(:L DataMaxCardinality(1 :p)) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) ObjectUnionOf(:L :M) ObjectUnionOf(:X1 :Y1) ObjectUnionOf(:X2 :Y2) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "deps__n_limit_in_disj",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMinCardinality(2 :p DataOneOf("a" "b" "c")) ObjectUnionOf(DataMaxCardinality(1 :p) :B))))"#,
    ),
    (
        "dt__n_fun_ge1",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p xsd:dateTime)))",
    ),
    (
        "dt__n_funsub",
        "FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:dateTime)))",
    ),
    (
        "dt__n_le2_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p xsd:dateTime))))",
    ),
    (
        "dt__n_le3_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p xsd:dateTime))))",
    ),
    (
        "dt__n_otherrole",
        "FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 xsd:dateTime) DataMinCardinality(2 :p xsd:dateTime))))",
    ),
    (
        "dt__n_sublimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p xsd:dateTime))))",
    ),
    (
        "int__n_chain_ge1",
        r#"FunctionalDataProperty(:p) SubObjectPropertyOf(ObjectPropertyChain(:q :q) :s) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:q owl:Thing))) SubClassOf(:A ObjectAllValuesFrom(:s DataMinCardinality(1 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__n_diamond_ge1",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:r :t2) SubDataPropertyOf(:t1 :p) SubDataPropertyOf(:t2 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(1 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__n_fun_ge1",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__n_funsub",
        r#"FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__n_le2_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__n_le3_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__n_otherrole",
        r#"FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__n_sublimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "str__n_chain_ge1",
        r#"FunctionalDataProperty(:p) SubObjectPropertyOf(ObjectPropertyChain(:q :q) :s) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:q owl:Thing))) SubClassOf(:A ObjectAllValuesFrom(:s DataMinCardinality(1 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__n_diamond_ge1",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:r :t2) SubDataPropertyOf(:t1 :p) SubDataPropertyOf(:t2 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(1 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__n_fun_ge1",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__n_funsub",
        r#"FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__n_le2_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__n_le3_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__n_otherrole",
        r#"FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 DataOneOf("a" "b" "c")) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__n_sublimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "strtop__n_fun_ge1",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(1 :p xsd:string)))",
    ),
    (
        "strtop__n_funsub",
        "FunctionalDataProperty(:r) SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:string)))",
    ),
    (
        "strtop__n_le2_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(2 :p xsd:string))))",
    ),
    (
        "strtop__n_le3_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(3 :p) DataMinCardinality(3 :p xsd:string))))",
    ),
    (
        "strtop__n_otherrole",
        "FunctionalDataProperty(:s2) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataSomeValuesFrom(:s2 xsd:string) DataMinCardinality(2 :p xsd:string))))",
    ),
    (
        "strtop__n_sublimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p xsd:string))))",
    ),
];

const POSITIVE: &[(&str, &str)] = &[
    (
        "bool__p_exact1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p xsd:boolean))))",
    ),
    (
        "bool__p_fun_ge2",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:boolean)))",
    ),
    (
        "bool__p_inv",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p xsd:boolean)))",
    ),
    (
        "bool__p_le0_ge1",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p xsd:boolean))))",
    ),
    (
        "bool__p_le1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p xsd:boolean))))",
    ),
    (
        "bool__p_superlimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r xsd:boolean))))",
    ),
    (
        "dbl__p_exact1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p xsd:double))))",
    ),
    (
        "dbl__p_fun_ge2",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:double)))",
    ),
    (
        "dbl__p_inv",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p xsd:double)))",
    ),
    (
        "dbl__p_le0_ge1",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p xsd:double))))",
    ),
    (
        "dbl__p_le1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p xsd:double))))",
    ),
    (
        "dbl__p_le2_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p xsd:double))))",
    ),
    (
        "dbl__p_superlimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r xsd:double))))",
    ),
    (
        "dec__p_exact1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__p_fun_ge2",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal))))"#,
    ),
    (
        "dec__p_inv",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal))))"#,
    ),
    (
        "dec__p_le0_ge1",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__p_le1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__p_le2_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dec__p_superlimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DatatypeRestriction(xsd:decimal xsd:minInclusive "0.0"^^xsd:decimal xsd:maxInclusive "1.0"^^xsd:decimal)))))"#,
    ),
    (
        "dt__p_exact1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p xsd:dateTime))))",
    ),
    (
        "dt__p_fun_ge2",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:dateTime)))",
    ),
    (
        "dt__p_inv",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p xsd:dateTime)))",
    ),
    (
        "dt__p_le0_ge1",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p xsd:dateTime))))",
    ),
    (
        "dt__p_le1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p xsd:dateTime))))",
    ),
    (
        "dt__p_le2_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p xsd:dateTime))))",
    ),
    (
        "dt__p_superlimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r xsd:dateTime))))",
    ),
    (
        "int__p_chain2",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:t1 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_chain_ge2",
        r#"FunctionalDataProperty(:p) SubObjectPropertyOf(ObjectPropertyChain(:q :q) :s) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:q owl:Thing))) SubClassOf(:A ObjectAllValuesFrom(:s DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__p_chain_mid",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:t1 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :t1) DataMinCardinality(2 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_diamond",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:r :t2) SubDataPropertyOf(:t1 :p) SubDataPropertyOf(:t2 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_eq_limit_on_p",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) EquivalentDataProperties(:p :r) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_eq_limit_on_r",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) EquivalentDataProperties(:p :r) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_exact1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_fun_ge2",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__p_inv",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer))))"#,
    ),
    (
        "int__p_le0_ge1",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_le1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_le2_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "int__p_superlimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)))))"#,
    ),
    (
        "str__p_chain2",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:t1 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_chain_ge2",
        r#"FunctionalDataProperty(:p) SubObjectPropertyOf(ObjectPropertyChain(:q :q) :s) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectSomeValuesFrom(:q owl:Thing))) SubClassOf(:A ObjectAllValuesFrom(:s DataMinCardinality(2 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__p_chain_mid",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:t1 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :t1) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_diamond",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) SubDataPropertyOf(:r :t1) SubDataPropertyOf(:r :t2) SubDataPropertyOf(:t1 :p) SubDataPropertyOf(:t2 :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_eq_limit_on_p",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) EquivalentDataProperties(:p :r) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_eq_limit_on_r",
        r#"Declaration(DataProperty(:t1)) Declaration(DataProperty(:t2)) EquivalentDataProperties(:p :r) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :r) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_exact1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_fun_ge2",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__p_inv",
        r#"FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p DataOneOf("a" "b" "c"))))"#,
    ),
    (
        "str__p_le0_ge1",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_le1_ge2",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_le2_ge3",
        r#"SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "str__p_superlimit",
        r#"SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r DataOneOf("a" "b" "c")))))"#,
    ),
    (
        "strtop__p_exact1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataExactCardinality(1 :p) DataMinCardinality(2 :p xsd:string))))",
    ),
    (
        "strtop__p_fun_ge2",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(:q DataMinCardinality(2 :p xsd:string)))",
    ),
    (
        "strtop__p_inv",
        "FunctionalDataProperty(:p) SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:q) DataMinCardinality(2 :p xsd:string)))",
    ),
    (
        "strtop__p_le0_ge1",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(0 :p) DataMinCardinality(1 :p xsd:string))))",
    ),
    (
        "strtop__p_le1_ge2",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :p xsd:string))))",
    ),
    (
        "strtop__p_le2_ge3",
        "SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(2 :p) DataMinCardinality(3 :p xsd:string))))",
    ),
    (
        "strtop__p_superlimit",
        "SubDataPropertyOf(:r :p) SubClassOf(:A ObjectSomeValuesFrom(:q ObjectIntersectionOf(DataMaxCardinality(1 :p) DataMinCardinality(2 :r xsd:string))))",
    ),
];
