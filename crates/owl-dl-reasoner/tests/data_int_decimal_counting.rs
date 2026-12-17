//! #742: the integers are decimals (OWL 2 §4.1), so a data count over a decimal range
//! counts integer values, and one over an integer range counts the decimals that are
//! whole numbers.
//!
//! Before, a value was counted only in its own bucket: `≤1 p.decimal[3,5]` with
//! `p(i, "4"^^xsd:integer)` and `p(i, "4.5"^^xsd:decimal)` was consistent, unsignalled
//! (`dropped {}`, not trusted). With `"4.0"^^xsd:decimal` it was detected. #741 made the
//! `DataIntersectionOf` spelling of the same limit reach that path, where it had been
//! dropped and signalled.
//!
//! Now each integer demand is also a demand in the decimal bucket (implied: the value
//! is a decimal), and a decimal demand that allows only whole numbers is also an
//! integer demand (implied: a whole point exactly, a set of whole numbers over its
//! integer hull). A decimal that is not whole is never counted in an integer range:
//! `4.5` is not an integer.
//!
//! ORACLE: `HermiT` 1.4.5 on every verdict below (the reference for integer vs decimal;
//! `Konclude` is wrong there). Records: `~/rustdl/sweeps/assurance/722/pr4/i742/`.
//!
//! Every positive has a twin that differs in one value and must stay satisfiable, so an
//! over-count (an FP) fails a named test too.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::time::Duration;

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://e/o>\nDeclaration(Class(:A)) Declaration(DataProperty(:p))\n\
         Declaration(DataProperty(:q)) Declaration(NamedIndividual(:i))\n{body}\n)\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

const DEC35: &str = r#"DatatypeRestriction(xsd:decimal xsd:minInclusive "3"^^xsd:decimal xsd:maxInclusive "5"^^xsd:decimal)"#;
const INT35: &str = r#"DatatypeRestriction(xsd:integer xsd:minInclusive "3"^^xsd:integer xsd:maxInclusive "5"^^xsd:integer)"#;

/// The two spellings of decimal [3,5] (#741 lowers the intersection to the same key).
fn dec_spellings() -> Vec<(&'static str, String)> {
    vec![
        ("facet", DEC35.to_string()),
        ("inter", format!("DataIntersectionOf({DEC35} xsd:decimal)")),
    ]
}

fn int_spellings() -> Vec<(&'static str, String)> {
    vec![
        ("facet", INT35.to_string()),
        ("inter", format!("DataIntersectionOf({INT35} xsd:integer)")),
    ]
}

fn int(v: &str) -> String {
    format!(r#""{v}"^^xsd:integer"#)
}

fn dec(v: &str) -> String {
    format!(r#""{v}"^^xsd:decimal"#)
}

/// `i : ≤1 p.R` with `p(i, a)` and `p(i, b)`.
fn abox(range: &str, a: &str, b: &str) -> String {
    format!(
        "ClassAssertion(DataMaxCardinality(1 :p {range}) :i)\n\
         DataPropertyAssertion(:p :i {a})\nDataPropertyAssertion(:p :i {b})"
    )
}

/// The consistency verdict; a give-up or a signalled cut fails, so a verdict here is
/// one the reasoner certifies.
fn consistent(id: &str, body: &str) -> bool {
    let o = parse(body);
    let (verdict, stats) = owl_dl_reasoner::is_consistent_with_stats(&o).expect("consistent");
    assert!(!stats.incomplete, "{id}: a give-up, not a verdict\n{body}");
    assert_eq!(
        owl_dl_reasoner::is_consistent_with_timeout(&o, Duration::from_secs(60)).expect("bounded"),
        Some(verdict),
        "{id}: bounded and unbounded disagree\n{body}"
    );
    verdict
}

fn assert_inconsistent(id: &str, body: &str) {
    assert!(
        !consistent(id, body),
        "{id}: a missed inconsistency\n{body}"
    );
}

fn assert_consistent(id: &str, body: &str) {
    assert!(consistent(id, body), "{id}: a false inconsistency\n{body}");
}

/// `A`'s satisfiability on the query and on both classifiers; they must agree.
fn class_sat(id: &str, body: &str) -> bool {
    let o = parse(body);
    let a = "http://e/A";
    let sat = owl_dl_reasoner::is_class_satisfiable(&o, a).expect("sat");
    let d = Duration::from_secs(30);
    let td = owl_dl_reasoner::classify_top_down_with_timeout(&o, d).expect("classify");
    let n2 = owl_dl_reasoner::classify_n2_with_timeout(&o, d).expect("classify n2");
    let unsat = |c: &owl_dl_reasoner::Classification| c.unsatisfiable_classes().contains(&a);
    assert_eq!(
        (unsat(&td), unsat(&n2)),
        (!sat, !sat),
        "{id}: the surfaces disagree (sat-query {sat})\n{body}"
    );
    sat
}

/// The #742 reproducer, both spellings: `4` (an integer) and `4.5` are two values in
/// decimal [3,5]. `HermiT`: inconsistent. Twins: `4` and `4.0` are one value
/// (consistent); `4` and `6` put one value in the range (consistent).
#[test]
fn an_integer_counts_in_a_decimal_limit() {
    for (k, r) in dec_spellings() {
        assert_inconsistent(
            &format!("int4-dec4.5/{k}"),
            &abox(&r, &int("4"), &dec("4.5")),
        );
        assert_inconsistent(&format!("int3-int5/{k}"), &abox(&r, &int("3"), &int("5")));
        assert_consistent(
            &format!("int4-dec4.0/{k}"),
            &abox(&r, &int("4"), &dec("4.0")),
        );
        assert_consistent(&format!("int4-int6/{k}"), &abox(&r, &int("4"), &int("6")));
        assert_consistent(
            &format!("int4-dec5.5/{k}"),
            &abox(&r, &int("4"), &dec("5.5")),
        );
    }
}

/// The reverse: `4.0` is the integer 4, so `4.0` and `5` are two values in integer
/// [3,5] (inconsistent). `4.5` is not an integer and must NOT count: `4.5` and `4` is
/// one value in the range (consistent). `4.0` and `4` are one value (consistent).
#[test]
fn a_whole_decimal_counts_in_an_integer_limit_and_a_fraction_does_not() {
    for (k, r) in int_spellings() {
        assert_inconsistent(
            &format!("dec4.0-int5/{k}"),
            &abox(&r, &dec("4.0"), &int("5")),
        );
        assert_inconsistent(
            &format!("dec3-dec5.00/{k}"),
            &abox(&r, &dec("3"), &dec("5.00")),
        );
        assert_consistent(
            &format!("dec4.5-int4/{k}"),
            &abox(&r, &dec("4.5"), &int("4")),
        );
        assert_consistent(
            &format!("dec3.5-dec4.5/{k}"),
            &abox(&r, &dec("3.5"), &dec("4.5")),
        );
        assert_consistent(
            &format!("dec4.0-int4/{k}"),
            &abox(&r, &dec("4.0"), &int("4")),
        );
    }
}

/// The same counts at class level, through `DataHasValue`:
/// `A ⊑ ≤1 p.R ⊓ ∃p.{a} ⊓ ∃p.{b}`.
#[test]
fn the_counts_hold_for_has_value_in_a_class() {
    let cls = |r: &str, a: &str, b: &str| {
        format!(
            "SubClassOf(:A ObjectIntersectionOf(DataMaxCardinality(1 :p {r}) \
             DataHasValue(:p {a}) DataHasValue(:p {b})))"
        )
    };
    for (k, r) in dec_spellings() {
        assert!(!class_sat(
            &format!("hv-dec/{k}"),
            &cls(&r, &int("4"), &dec("4.5"))
        ));
        assert!(class_sat(
            &format!("hv-dec-twin/{k}"),
            &cls(&r, &int("4"), &dec("4.0"))
        ));
    }
    for (k, r) in int_spellings() {
        assert!(!class_sat(
            &format!("hv-int/{k}"),
            &cls(&r, &dec("4.0"), &int("5"))
        ));
        assert!(class_sat(
            &format!("hv-int-twin/{k}"),
            &cls(&r, &dec("4.5"), &int("5"))
        ));
    }
}

/// A limit on a super-role counts a sub-role's integer: `q ⊑ p`, `≤1 p.decimal[3,5]`,
/// `q(i, 4)`, `p(i, 4.5)`. `HermiT`: inconsistent. Twin `4.0` for `4.5`: consistent.
#[test]
fn a_super_role_limit_counts_a_sub_role_integer() {
    let body = |b: &str| {
        format!(
            "SubDataPropertyOf(:q :p)\nClassAssertion(DataMaxCardinality(1 :p {DEC35}) :i)\n\
             DataPropertyAssertion(:q :i {})\nDataPropertyAssertion(:p :i {b})",
            int("4")
        )
    };
    assert_inconsistent("sub-q", &body(&dec("4.5")));
    assert_consistent("sub-q-twin", &body(&dec("4.0")));
}

/// A filter of the other bucket: `∀p.decimal[0,1]` with the integer `5` (unsat) or `1`
/// (sat); `∀p.integer[0,3]` with the decimal `4.0` (unsat) or `3.0` (sat). This does not
/// guard #742: it passes with either copy switched off (an existing check decides it).
///
/// Not decided, on main and here alike: a decimal that is not whole under an integer
/// filter or range. `DataPropertyRange(p integer[3,5])` with `p(i, 4.5)` is inconsistent
/// (`4.5` is no integer) but reads consistent, signalled by `relies_on_trusted_consistency`
/// and `data_case_split_risk` (the #589 note). Not pinned either way.
#[test]
fn a_filter_reads_the_other_bucket() {
    let cls = |filter: &str, v: &str| {
        format!(
            "SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p {filter}) \
             DataHasValue(:p {v})))"
        )
    };
    let d01 = r#"DatatypeRestriction(xsd:decimal xsd:minInclusive "0"^^xsd:decimal xsd:maxInclusive "1"^^xsd:decimal)"#;
    let i03 = r#"DatatypeRestriction(xsd:integer xsd:minInclusive "0"^^xsd:integer xsd:maxInclusive "3"^^xsd:integer)"#;
    assert!(!class_sat("dec-filter-int5", &cls(d01, &int("5"))));
    assert!(class_sat("dec-filter-int1", &cls(d01, &int("1"))));
    assert!(!class_sat("int-filter-dec4.0", &cls(i03, &dec("4.0"))));
    assert!(class_sat("int-filter-dec3.0", &cls(i03, &dec("3.0"))));
}

/// A copied demand carries its premises' dependencies, so a clash it causes backjumps to
/// the disjunct that chose the value and the search tries the other one. Each case is
/// satisfiable only through its second disjunct; a copy with empty deps closes the first
/// branch as if nothing could be undone and reads unsat (the #741 review's sabotage: 9 of
/// 16 such canaries went false-unsat while every other test passed). `HermiT`: all
/// satisfiable. Records: Fable's `fable741/c5/s{1,10,11}`.
///
/// - `s1`: `(X ⊔ Y) ⊓ (p=4 ⊔ p=6) ⊓ p=4.5 ⊓ ≤1 p.decimal[3,5]`; `6` leaves one value in range.
/// - `s10`: `(p=4.0 ⊔ p=6.0) ⊓ (X ⊔ Y) ⊓ p=5 ⊓ ≤1 p.integer[3,5]`; `6.0` does.
/// - `s11`: `(∀p.decimal[0,1] ⊔ ∀p.decimal[3,5]) ⊓ (X ⊔ Y) ⊓ (p=7 ⊔ p=4)`; `[3,5]` with `4`.
#[test]
fn a_copied_demand_carries_its_dependencies() {
    let xy = "Declaration(Class(:X)) Declaration(Class(:Y))\n";
    let cases = [
        (
            "s1",
            format!(
                "ObjectUnionOf(:X :Y) ObjectUnionOf(DataHasValue(:p {}) DataHasValue(:p {})) \
                 DataHasValue(:p {}) DataMaxCardinality(1 :p {DEC35})",
                int("4"),
                int("6"),
                dec("4.5")
            ),
        ),
        (
            "s10",
            format!(
                "ObjectUnionOf(DataHasValue(:p {}) DataHasValue(:p {})) ObjectUnionOf(:X :Y) \
                 DataHasValue(:p {}) DataMaxCardinality(1 :p {INT35})",
                dec("4.0"),
                dec("6.0"),
                int("5")
            ),
        ),
        (
            "s11",
            format!(
                "ObjectUnionOf(DataAllValuesFrom(:p {}) DataAllValuesFrom(:p {DEC35})) \
                 ObjectUnionOf(:X :Y) ObjectUnionOf(DataHasValue(:p {}) DataHasValue(:p {}))",
                r#"DatatypeRestriction(xsd:decimal xsd:minInclusive "0"^^xsd:decimal xsd:maxInclusive "1"^^xsd:decimal)"#,
                int("7"),
                int("4")
            ),
        ),
    ];
    for (id, conj) in cases {
        let tbox = format!("{xy}SubClassOf(:A ObjectIntersectionOf({conj}))");
        assert!(class_sat(id, &tbox), "{id}: a false unsat\n{tbox}");
        assert_consistent(
            &format!("{id}.abox"),
            &format!("{tbox}\nClassAssertion(:A :i)"),
        );
    }
}
