//! #722 PR4 item 4: a `DataIntersectionOf` is lowered exactly in every position.
//!
//! Before, conversion folded an intersection to one key only directly under `∃`, `∀` and
//! `DataPropertyRange`. An **empty** intersection became `⊥` under `∃` only; under `∀` and
//! Range the axiom dropped. Under a data cardinality, a complement or a union member, any
//! intersection dropped. Each drop was signalled (`dropped`), so these were sound misses.
//!
//! Now an empty intersection is `∀p.⊥` / range `⊥` (exact: "no value at all"), a data
//! cardinality over it folds (`≥n p.⊥` is `⊥` for n ≥ 1, `≤n p.⊥` is `⊤`), and a non-empty
//! intersection under a cardinality or a complement lowers to the key it folds to.
//!
//! Every positive is adjudicated by hand in its comment and checked on three surfaces
//! (the query, classify top-down and n²). Every positive has a negative twin that differs
//! in one piece, so a lowering that over-approximates (an FP) fails a named test too.
//! Empty intersections are drawn from four value spaces: string patterns, integer
//! facets, a cross-datatype pair and a string enumeration against a pattern.

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://e/o>\nDeclaration(Class(:A)) Declaration(Class(:C))\n\
         Declaration(DataProperty(:p))\n{body}\n)\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

fn pat(p: &str) -> String {
    format!(r#"DatatypeRestriction(xsd:string xsd:pattern "{p}")"#)
}

fn inter(a: &str, b: &str) -> String {
    format!("DataIntersectionOf({a} {b})")
}

/// Four empty intersections, one per value-space shape.
fn empties() -> Vec<(&'static str, String)> {
    vec![
        ("str", inter(&pat("a+"), &pat("b+"))),
        (
            "int",
            inter(
                r#"DatatypeRestriction(xsd:integer xsd:minInclusive "5"^^xsd:integer)"#,
                r#"DatatypeRestriction(xsd:integer xsd:maxInclusive "2"^^xsd:integer)"#,
            ),
        ),
        ("xtype", inter("xsd:integer", "xsd:string")),
        ("oneof", inter(r#"DataOneOf("c")"#, &pat("a+"))),
    ]
}

/// A non-empty intersection of each shape, the negative twin of `empties`.
fn nonempties() -> Vec<(&'static str, String)> {
    vec![
        ("str", inter(&pat("a+"), &pat("[ab]+"))),
        (
            "int",
            inter(
                r#"DatatypeRestriction(xsd:integer xsd:minInclusive "2"^^xsd:integer)"#,
                r#"DatatypeRestriction(xsd:integer xsd:maxInclusive "5"^^xsd:integer)"#,
            ),
        ),
        ("xtype", inter("xsd:integer", "xsd:integer")),
        ("oneof", inter(r#"DataOneOf("aa")"#, &pat("a+"))),
    ]
}

#[derive(Debug)]
struct Answers {
    sat: bool,
    unsat_top_down: bool,
    unsat_n2: bool,
    dropped: String,
}

fn answers(body: &str) -> Answers {
    let onto = parse(body);
    let a = "http://e/A";
    let sat = owl_dl_reasoner::is_class_satisfiable(&onto, a).expect("sat");
    let d = Duration::from_secs(30);
    let td = owl_dl_reasoner::classify_top_down_with_timeout(&onto, d).expect("classify");
    let n2 = owl_dl_reasoner::classify_n2_with_timeout(&onto, d).expect("classify n2");
    let has = |c: &owl_dl_reasoner::Classification| c.unsatisfiable_classes().contains(&a);
    Answers {
        sat,
        unsat_top_down: has(&td),
        unsat_n2: has(&n2),
        dropped: format!("{:?}", td.stats().dropped),
    }
}

fn assert_unsat(id: &str, body: &str) {
    let r = answers(body);
    assert!(
        !r.sat && r.unsat_top_down && r.unsat_n2,
        "{id}: a missed unsat: {r:?}\n{body}"
    );
}

fn assert_sat(id: &str, body: &str) {
    let r = answers(body);
    assert!(
        r.sat && !r.unsat_top_down && !r.unsat_n2,
        "{id}: a false unsat: {r:?}\n{body}"
    );
}

/// Nothing in `body` was dropped: the shape converts, so a miss there would be certified.
fn assert_converts(id: &str, body: &str) {
    let r = answers(body);
    assert!(
        r.dropped.contains("by_kind: {}"),
        "{id}: still dropped: {}\n{body}",
        r.dropped
    );
}

/// `A ⊑ ∀p.E ⊓ ∃p.rdfs:Literal` with `E` empty: `A`'s value must lie in `E`. Unsat.
/// Twin: the same with `E` non-empty is satisfiable, and `∀p.E` alone is satisfiable
/// (no value at all).
#[test]
fn forall_over_an_empty_intersection_is_no_value() {
    for (k, e) in empties() {
        let body = format!(
            "SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p {e}) \
             DataSomeValuesFrom(:p rdfs:Literal)))"
        );
        assert_unsat(&format!("all/{k}"), &body);
        assert_converts(&format!("all/{k}"), &body);
        assert_sat(
            &format!("all-alone/{k}"),
            &format!("SubClassOf(:A ObjectIntersectionOf(:C DataAllValuesFrom(:p {e})))"),
        );
    }
    for (k, e) in nonempties() {
        assert_sat(
            &format!("all-nonempty/{k}"),
            &format!(
                "SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p {e}) \
                 DataSomeValuesFrom(:p rdfs:Literal)))"
            ),
        );
    }
}

/// `DataPropertyRange(p, E)` with `E` empty: no individual has a `p` value, so
/// `A ⊑ ∃p.rdfs:Literal` is unsat. Twin: a non-empty range leaves `A` satisfiable, and
/// the empty range alone leaves `A` satisfiable.
#[test]
fn an_empty_range_means_no_value() {
    for (k, e) in empties() {
        let body = format!(
            "DataPropertyRange(:p {e})\nSubClassOf(:A DataSomeValuesFrom(:p rdfs:Literal))"
        );
        assert_unsat(&format!("range/{k}"), &body);
        assert_converts(&format!("range/{k}"), &body);
        assert_sat(
            &format!("range-alone/{k}"),
            &format!("DataPropertyRange(:p {e})\nSubClassOf(:A :C)"),
        );
    }
    for (k, e) in nonempties() {
        assert_sat(
            &format!("range-nonempty/{k}"),
            &format!(
                "DataPropertyRange(:p {e})\nSubClassOf(:A DataSomeValuesFrom(:p rdfs:Literal))"
            ),
        );
    }
}

/// Cardinalities over an empty intersection: `≥1 p.E` and `=2 p.E` are `⊥`; `≤0 p.E` is
/// `⊤`, so `A ⊑ ¬(≤0 p.E)` is unsat. Twins: `≥0`, `=0`, `≤0` and `≤1` over `E` are `⊤`,
/// and `≥1` over a non-empty intersection is satisfiable.
#[test]
fn a_count_over_an_empty_intersection_folds() {
    for (k, e) in empties() {
        for (form, shape) in [
            ("min1", format!("DataMinCardinality(1 :p {e})")),
            ("exact2", format!("DataExactCardinality(2 :p {e})")),
            (
                "not-max0",
                format!("ObjectComplementOf(DataMaxCardinality(0 :p {e}))"),
            ),
        ] {
            let body = format!("SubClassOf(:A {shape})");
            assert_unsat(&format!("{form}/{k}"), &body);
            assert_converts(&format!("{form}/{k}"), &body);
        }
        for (form, shape) in [
            ("min0", format!("DataMinCardinality(0 :p {e})")),
            ("exact0", format!("DataExactCardinality(0 :p {e})")),
            ("max0", format!("DataMaxCardinality(0 :p {e})")),
            ("max1", format!("DataMaxCardinality(1 :p {e})")),
        ] {
            let body = format!("SubClassOf(:A ObjectIntersectionOf(:C {shape}))");
            assert_sat(&format!("{form}/{k}"), &body);
            assert_converts(&format!("{form}/{k}"), &body);
        }
    }
    for (k, e) in nonempties() {
        assert_sat(
            &format!("min1-nonempty/{k}"),
            &format!("SubClassOf(:A DataMinCardinality(1 :p {e}))"),
        );
    }
}

/// A count over a NON-empty intersection is its folded key: `[ab]+ ∩ length 1` is
/// `{"a", "b"}`, so `≥3 p.(…)` is unsat (pigeonhole) and `≥2 p.(…)` is not. Before, the
/// whole axiom dropped.
#[test]
fn a_count_over_a_nonempty_intersection_is_its_key() {
    let k = inter(
        &pat("[ab]+"),
        r#"DatatypeRestriction(xsd:string xsd:length "1"^^xsd:integer)"#,
    );
    let body = format!("SubClassOf(:A DataMinCardinality(3 :p {k}))");
    assert_unsat("min3-ab1", &body);
    assert_converts("min3-ab1", &body);
    assert_sat(
        "min2-ab1",
        &format!("SubClassOf(:A DataMinCardinality(2 :p {k}))"),
    );
    // An integer twin: [2, 4] ∩ [3, 9] is {3, 4}.
    let ki = inter(
        r#"DatatypeRestriction(xsd:integer xsd:minInclusive "2"^^xsd:integer xsd:maxInclusive "4"^^xsd:integer)"#,
        r#"DatatypeRestriction(xsd:integer xsd:minInclusive "3"^^xsd:integer xsd:maxInclusive "9"^^xsd:integer)"#,
    );
    assert_unsat(
        "min3-int34",
        &format!("SubClassOf(:A DataMinCardinality(3 :p {ki}))"),
    );
    assert_sat(
        "min2-int34",
        &format!("SubClassOf(:A DataMinCardinality(2 :p {ki}))"),
    );
}

/// A complement of an intersection is the complement of its key: with
/// `K = a+ ∩ [ab]{2}` = `{"aa"}`, `∃p.¬K ⊓ ∀p.{"aa"}` is unsat, and with `∀p.a+` instead
/// it is satisfiable (`"a"` is outside `K`).
#[test]
fn a_complement_of_an_intersection_is_exact() {
    let k = inter(&pat("a+"), &pat("[ab]{2}"));
    let body = format!(
        "SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p DataComplementOf({k})) \
         DataAllValuesFrom(:p {})))",
        pat("aa")
    );
    assert_unsat("compl-aa", &body);
    assert_converts("compl-aa", &body);
    assert_sat(
        "compl-a+",
        &format!(
            "SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p DataComplementOf({k})) \
             DataAllValuesFrom(:p {})))",
            pat("a+")
        ),
    );
}

/// Unsat, or the shape is dropped and says so: never a silent satisfiable.
fn assert_unsat_or_dropped(id: &str, body: &str) {
    let r = answers(body);
    let decided = !r.sat && r.unsat_top_down && r.unsat_n2;
    let signalled = !r.dropped.contains("by_kind: {}");
    assert!(
        decided || (r.sat && signalled),
        "{id}: neither decided nor signalled: {r:?}\n{body}"
    );
}

fn restr(dt: &str, facet: &str, v: &str) -> String {
    format!(r#"DatatypeRestriction({dt} xsd:{facet} "{v}"^^{dt})"#)
}

/// #741 review (Fable): the edges of the value spaces an intersection meets.
/// - `integer[≥2.5] ∩ decimal[≤3]` is `{3}`: one value, never empty. The mixed integer
///   facet drops today, so `≥2` must be unsat or signalled.
/// - `nonNegativeInteger ∩ nonPositiveInteger` is `{0}`: `≥1` sat, `≥2` unsat.
/// - `float[≥0.0] ∩ float[≤-0.0]` is the zero point, which holds two floats (`+0`, `-0`,
///   #590; equal under the facets): `≥2` sat, `≥3` unsat.
#[test]
fn an_intersection_at_a_value_space_edge_counts_right() {
    let n = |k: u32, x: &str| format!("SubClassOf(:A DataMinCardinality({k} :p {x}))");
    let intdec = inter(
        r#"DatatypeRestriction(xsd:integer xsd:minInclusive "2.5"^^xsd:decimal)"#,
        &restr("xsd:decimal", "maxInclusive", "3"),
    );
    assert_sat("intdec-1", &n(1, &intdec));
    assert_unsat_or_dropped("intdec-2", &n(2, &intdec));
    let nn = inter("xsd:nonNegativeInteger", "xsd:nonPositiveInteger");
    assert_sat("nnnp-1", &n(1, &nn));
    assert_unsat("nnnp-2", &n(2, &nn));
    assert_converts("nnnp-2", &n(2, &nn));
    let zero = inter(
        &restr("xsd:float", "minInclusive", "0.0"),
        &restr("xsd:float", "maxInclusive", "-0.0"),
    );
    assert_sat("fzero-2", &n(2, &zero));
    assert_unsat("fzero-3", &n(3, &zero));
    assert_converts("fzero-3", &n(3, &zero));
}

/// A point intersection `T[≥v] ∩ T[≤v]` in each dense value space (float, double,
/// decimal, dateTime) under a cardinality (`≥1` sat, `≥2` unsat) and under a complement
/// (`∀p.¬X` with the value `v`: unsat; with another value: sat).
///
/// dateTime's `≥2` is not asserted: `HermiT` holds one instant written with different
/// timezone offsets to be distinct values, so `≥2` over a dateTime point is satisfiable for
/// it, and rustdl counts the point as one value. Which reading OWL 2 means is open (#741
/// review record, `i742/hermit-ctl2.out`), so this test pins neither.
#[test]
fn a_dense_point_intersection_under_a_count_and_a_complement() {
    let spaces = [
        ("float", "xsd:float", "1.5", "2.5"),
        ("double", "xsd:double", "1.5", "2.5"),
        ("decimal", "xsd:decimal", "1.5", "2.5"),
        (
            "dateTime",
            "xsd:dateTime",
            "2020-01-01T00:00:00",
            "2021-01-01T00:00:00",
        ),
    ];
    for (k, dt, v, other) in spaces {
        let x = inter(&restr(dt, "minInclusive", v), &restr(dt, "maxInclusive", v));
        let n = |c: u32| format!("SubClassOf(:A DataMinCardinality({c} :p {x}))");
        assert_sat(&format!("{k}/min1"), &n(1));
        assert_converts(&format!("{k}/min2"), &n(2));
        if k != "dateTime" {
            assert_unsat(&format!("{k}/min2"), &n(2));
        }
        let cmp = |w: &str| {
            format!(
                r#"SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p DataComplementOf({x})) DataHasValue(:p "{w}"^^{dt})))"#
            )
        };
        assert_unsat(&format!("{k}/compl-in"), &cmp(v));
        assert_converts(&format!("{k}/compl-in"), &cmp(v));
        assert_sat(&format!("{k}/compl-out"), &cmp(other));
    }
}
