//! #760: `xsd:dateTimeStamp` (in the OWL 2 datatype map, §4.7) is reasoned with, on the
//! `xsd:dateTime` machinery; #759: `xsd:date` (not in the map) is kept but every axiom
//! using it is reported in `dropped` as approximated.
//!
//! Every expectation below was adjudicated with `HermiT` (robot.jar), except the
//! `xsd:date` ones, which `HermiT` refuses (`UnsupportedDatatypeException`: "`HermiT`
//! supports all and only the datatypes of the OWL 2 datatype map"). Negatives first:
//! each must stay satisfiable or non-subsumed; a key seeded too strongly makes one of
//! them a false positive.
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::Classification;
use std::io::Cursor;
use std::time::Duration;

const NS: &str = "http://example.org/t#";

const DATE_LABEL: &str = "approximated (xsd:date: outside the OWL 2 datatype map, \
                          cross-datatype disjointness only within a single data range)";
const LANG_LABEL: &str = "approximated (rdf:langString: outside the OWL 2 datatype map; \
                          RDF 1.1 value space assumed)";
const DTS_COMBINATION: &str =
    "xsd:dateTimeStamp: approximated (combinations of bounded dateTime ranges)";

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<{NS}>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)\n\
         Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)\n\
         Ontology(<http://example.org/t>\n\
         Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E))\n\
         Declaration(DataProperty(:p)) Declaration(NamedIndividual(:i))\n\
         {body}\n)"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

fn classify(body: &str) -> Classification {
    owl_dl_reasoner::classify_top_down_with_timeout(&onto(body), Duration::from_secs(20))
        .expect("classify")
}

fn unsat(c: &Classification) -> Vec<String> {
    let mut v: Vec<String> = c
        .unsatisfiable_classes()
        .iter()
        .filter_map(|s| s.strip_prefix(NS).map(str::to_string))
        .collect();
    v.sort();
    v
}

fn sub(c: &Classification, a: &str, b: &str) -> bool {
    c.is_subclass(&format!("{NS}{a}"), &format!("{NS}{b}"))
}

fn dropped_keys(c: &Classification) -> Vec<String> {
    c.stats().dropped.by_kind().keys().cloned().collect()
}

fn consistent(body: &str) -> bool {
    owl_dl_reasoner::is_consistent(&onto(body)).expect("consistency")
}

const SOME_LIT: &str = "SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))";
const DT_POINT_FACET: &str = r#"DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime xsd:maxInclusive "2020-01-01T00:00:00"^^xsd:dateTime)"#;

fn dts_and_dt_range(min: &str, max: &str) -> String {
    format!(
        r#"SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTimeStamp DatatypeRestriction(xsd:dateTime xsd:minInclusive "{min}"^^xsd:dateTime xsd:maxInclusive "{max}"^^xsd:dateTime))))"#
    )
}

// ── Negatives: HermiT says satisfiable / not subsumed / consistent ─────────────

#[test]
fn n1_datetime_and_datetimestamp_ranges_overlap() {
    let c = classify(&format!(
        "DataPropertyRange(:p xsd:dateTime) DataPropertyRange(:p xsd:dateTimeStamp) {SOME_LIT}"
    ));
    assert!(unsat(&c).is_empty());
    assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
}

#[test]
fn n2_some_datetime_all_datetimestamp_is_satisfiable() {
    let c = classify(
        "SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTime) \
         DataAllValuesFrom(:p xsd:dateTimeStamp)))",
    );
    assert!(unsat(&c).is_empty());
}

#[test]
fn n5_datetime_is_not_subsumed_by_datetimestamp() {
    let c = classify(
        "EquivalentClasses(:D DataSomeValuesFrom(:p xsd:dateTime)) \
         EquivalentClasses(:E DataSomeValuesFrom(:p xsd:dateTimeStamp))",
    );
    assert!(!sub(&c, "D", "E"), "∃p.dateTime ⋢ ∃p.dateTimeStamp");
    assert!(sub(&c, "E", "D"), "∃p.dateTimeStamp ⊑ ∃p.dateTime");
}

#[test]
fn n6_datetime_minus_datetimestamp_is_not_empty() {
    let c = classify(
        "SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTime \
         DataComplementOf(xsd:dateTimeStamp))))",
    );
    assert!(unsat(&c).is_empty());
    assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
}

#[test]
fn n7_datetimestamp_fits_a_half_open_datetime_range() {
    let c = classify(
        r#"DataPropertyRange(:p DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime))
        SubClassOf(:C DataSomeValuesFrom(:p xsd:dateTimeStamp))"#,
    );
    assert!(unsat(&c).is_empty());
}

#[test]
fn n8_two_datetimestamps_are_satisfiable() {
    let c = classify(
        "SubClassOf(:C DataMinCardinality(2 :p xsd:dateTimeStamp)) \
         DataPropertyRange(:p xsd:dateTime)",
    );
    assert!(unsat(&c).is_empty());
    assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
}

/// The 28h rule's satisfiable side: 28h + 1s, two days, a leap-year February.
#[test]
fn n9_wide_datetime_ranges_hold_timezoned_values() {
    for (min, max) in [
        ("2020-01-01T00:00:00", "2020-01-02T04:00:01"),
        ("2020-01-01T00:00:00", "2020-01-03T00:00:00"),
        ("2020-02-28T12:00:00", "2020-03-01T12:00:00"),
    ] {
        let c = classify(&dts_and_dt_range(min, max));
        assert!(unsat(&c).is_empty(), "[{min}, {max}]");
    }
    let c = classify(
        r#"SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:dateTimeStamp xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime xsd:maxInclusive "2020-01-05T00:00:00"^^xsd:dateTime)))"#,
    );
    assert!(unsat(&c).is_empty(), "dateTimeStamp[4 days]");
}

#[test]
fn n10_functional_with_a_wide_range_is_satisfiable() {
    let c = classify(
        r#"FunctionalDataProperty(:p)
        SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) DataSomeValuesFrom(:p DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime))))"#,
    );
    assert!(unsat(&c).is_empty());
}

#[test]
fn n11_timezoned_literals_are_consistent_with_either_range() {
    assert!(consistent(
        r#"DataPropertyRange(:p xsd:dateTimeStamp) DataPropertyAssertion(:p :i "2020-01-01T00:00:00Z"^^xsd:dateTime)"#
    ));
    assert!(consistent(
        r#"DataPropertyRange(:p xsd:dateTime) DataPropertyAssertion(:p :i "2020-01-01T00:00:00Z"^^xsd:dateTimeStamp)"#
    ));
}

// ── Positives: HermiT says unsatisfiable / subsumed / inconsistent ─────────────

/// The #760 reproducer, and its `xsd:string` twin.
#[test]
fn p1_datetimestamp_is_disjoint_from_integer_and_string() {
    for other in ["xsd:integer", "xsd:string"] {
        let c = classify(&format!(
            "DataPropertyRange(:p xsd:dateTimeStamp) DataPropertyRange(:p {other}) {SOME_LIT}"
        ));
        assert_eq!(unsat(&c), ["C"], "{other}");
        assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
        assert!(c.completeness_guaranteed(), "{other}");
    }
}

#[test]
fn p3_datetimestamp_minus_datetime_is_empty() {
    let c = classify(
        "SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTimeStamp \
         DataComplementOf(xsd:dateTime))))",
    );
    assert_eq!(unsat(&c), ["C"]);
    let c = classify(
        "SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) \
         DataAllValuesFrom(:p DataComplementOf(xsd:dateTime))))",
    );
    assert_eq!(unsat(&c), ["C"], "∃p.S ⊓ ∀p.¬dateTime");
}

#[test]
fn p4_complement_of_datetime_is_subsumed_by_complement_of_datetimestamp() {
    let c = classify(
        "EquivalentClasses(:D DataSomeValuesFrom(:p DataComplementOf(xsd:dateTime))) \
         EquivalentClasses(:E DataSomeValuesFrom(:p DataComplementOf(xsd:dateTimeStamp)))",
    );
    assert!(sub(&c, "D", "E"));
    assert!(!sub(&c, "E", "D"));
}

#[test]
fn p5_a_timezone_less_literal_is_not_a_datetimestamp() {
    assert!(!consistent(
        r#"DataPropertyRange(:p xsd:dateTimeStamp) DataPropertyAssertion(:p :i "2020-01-01T00:00:00"^^xsd:dateTime)"#
    ));
    assert!(!consistent(
        r#"DataPropertyRange(:p xsd:dateTimeStamp) DataPropertyAssertion(:p :i "true"^^xsd:boolean)"#
    ));
    let c = classify(
        r#"DataPropertyRange(:p xsd:dateTimeStamp) SubClassOf(:C DataHasValue(:p "2020-01-01T00:00:00"^^xsd:dateTime))"#,
    );
    assert_eq!(unsat(&c), ["C"], "hasValue");
}

#[test]
fn p6_timezone_less_enumerations_and_points_exclude_datetimestamp() {
    let c = classify(
        r#"SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) DataAllValuesFrom(:p DataOneOf("2020-01-01T00:00:00"^^xsd:dateTime "2021-01-01T00:00:00"^^xsd:dateTime))))"#,
    );
    assert_eq!(unsat(&c), ["C"], "enumeration");
    let c = classify(&format!(
        "SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTimeStamp {DT_POINT_FACET})))"
    ));
    assert_eq!(unsat(&c), ["C"], "point facet");
}

/// The 28h rule's empty side: 1h, exactly 28h, a non-leap February, and the same
/// through `xsd:dateTimeStamp`'s own facets.
#[test]
fn p7_narrow_datetime_ranges_hold_no_timezoned_value() {
    for (min, max) in [
        ("2020-01-01T00:00:00", "2020-01-01T01:00:00"),
        ("2020-01-01T00:00:00", "2020-01-02T04:00:00"),
        ("2021-02-28T12:00:00", "2021-03-01T12:00:00"),
    ] {
        let c = classify(&dts_and_dt_range(min, max));
        assert_eq!(unsat(&c), ["C"], "[{min}, {max}]");
    }
    let c = classify(
        r#"SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:dateTimeStamp xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime xsd:maxInclusive "2020-01-01T12:00:00"^^xsd:dateTime)))"#,
    );
    assert_eq!(unsat(&c), ["C"], "dateTimeStamp[12h]");
}

#[test]
fn p8_functional_with_a_timezone_less_value_is_unsat() {
    let c = classify(
        r#"FunctionalDataProperty(:p)
        SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) DataHasValue(:p "2020-01-01T00:00:00"^^xsd:dateTime)))"#,
    );
    assert_eq!(unsat(&c), ["C"]);
}

// ── Signalled residuals (HermiT: unsat; rustdl misses, and says so) ─────────────

/// Two range keys that each admit timezoned values but meet in under 28h.
#[test]
fn r1_two_wide_ranges_meeting_narrowly_are_signalled() {
    let c = classify(
        r#"SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTimeStamp DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime) DatatypeRestriction(xsd:dateTime xsd:maxInclusive "2020-01-02T00:00:00"^^xsd:dateTime))))"#,
    );
    assert!(unsat(&c).is_empty(), "a decided case: flip this test");
    assert!(dropped_keys(&c).contains(&DTS_COMBINATION.to_string()));
    assert!(!c.completeness_guaranteed());
}

/// `≤n p.dateTime` is counted by the concrete-domain check, which does not map `S`; the
/// entailed `∃p.dateTime` demand conversion adds next to `∃p.S` (only in an ontology
/// with a data cardinality) is what it counts (`HermiT`: unsat for all three).
#[test]
fn p9_a_datetime_count_sees_datetimestamp_successors() {
    for body in [
        "SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) \
         DataMaxCardinality(0 :p xsd:dateTime)))",
        "SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p DataIntersectionOf(\
         xsd:dateTimeStamp xsd:dateTime)) DataMaxCardinality(0 :p xsd:dateTime)))",
        "SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:dateTimeStamp) \
         DataAllValuesFrom(:p xsd:dateTime) DataMaxCardinality(0 :p xsd:dateTime)))",
    ] {
        assert_eq!(unsat(&classify(body)), ["C"], "{body}");
    }
}

/// A `dateTimeStamp` range is no counting range, so a count beside it is not decided
/// against it (`HermiT`: inconsistent); `data_case_split_risk` says so.
#[test]
fn r2_a_count_under_a_datetimestamp_range_is_signalled() {
    let o = onto(
        r#"DataPropertyRange(:p xsd:dateTimeStamp) ClassAssertion(DataMinCardinality(2 :p DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) :i)"#,
    );
    let (c, stats) = owl_dl_reasoner::is_consistent_with_stats(&o).expect("consistency");
    assert!(!c || stats.data_case_split_risk, "a determined consistent");
}

// ── #759: xsd:date ─────────────────────────────────────────────────────────────

/// The reporter's reproducer: still satisfiable (no oracle decides `date` × `integer`),
/// but no longer certified, and `dropped` names the approximation.
#[test]
fn d1_date_with_integer_is_reported_as_approximated() {
    let c = classify(&format!(
        "DataPropertyRange(:p xsd:date) DataPropertyRange(:p xsd:integer) {SOME_LIT}"
    ));
    assert!(unsat(&c).is_empty());
    assert_eq!(
        dropped_keys(&c),
        [format!("DataPropertyRange: {DATE_LABEL}")],
        "{:?}",
        c.stats().dropped
    );
    assert!(!c.completeness_guaranteed());
}

/// What `xsd:date` reasoning there was is kept: a facet range under the bare type.
#[test]
fn d2_date_reasoning_is_kept() {
    let c = classify(
        r#"EquivalentClasses(:D DataSomeValuesFrom(:p DatatypeRestriction(xsd:date xsd:minInclusive "2020-01-01"^^xsd:date)))
        EquivalentClasses(:E DataSomeValuesFrom(:p xsd:date))"#,
    );
    assert!(sub(&c, "D", "E"));
    assert!(!sub(&c, "E", "D"));
    assert_eq!(c.stats().dropped.total(), 2);
}

/// A literal of type `xsd:date` counts too, and nothing without one does.
#[test]
fn d3_date_literals_are_reported_and_other_axioms_are_not() {
    let c = classify(r#"SubClassOf(:C DataHasValue(:p "2020-01-01"^^xsd:date))"#);
    assert_eq!(dropped_keys(&c), [format!("SubClassOf: {DATE_LABEL}")]);
    let c = classify(r#"SubClassOf(:C DataHasValue(:p "2020-01-01T00:00:00"^^xsd:dateTime))"#);
    assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
}

// ── Found by the #759 survey: a bare `rdf:langString` range ─────────────────────

/// Pins today's behaviour, not a verdict: `rdf:langString` is outside the OWL 2 datatype
/// map, so no OWL 2 answer exists. A bare range is not claimed disjoint from `xsd:string`
/// in the `TBox` (RDF 1.1 says it is; `HermiT` reads it as holding plain strings), and it
/// holds language-tagged values.
#[test]
fn l1_bare_langstring_still_meets_strings() {
    let c = classify(&format!(
        "DataPropertyRange(:p rdf:langString) DataPropertyRange(:p xsd:string) {SOME_LIT}"
    ));
    assert!(unsat(&c).is_empty());
    let c =
        classify(r#"DataPropertyRange(:p rdf:langString) SubClassOf(:C DataHasValue(:p "a"@en))"#);
    assert!(unsat(&c).is_empty());
}

/// Positives (`HermiT`: unsat): before, the integer case was satisfiable and certified.
#[test]
fn l2_bare_langstring_is_disjoint_from_non_text_families() {
    let c = classify(&format!(
        "DataPropertyRange(:p rdf:langString) DataPropertyRange(:p xsd:integer) {SOME_LIT}"
    ));
    assert_eq!(unsat(&c), ["C"], "integer");
    for other in ["xsd:boolean", "xsd:dateTimeStamp"] {
        let c = classify(&format!(
            "DataPropertyRange(:p rdf:langString) SubClassOf(:C DataSomeValuesFrom(:p {other}))"
        ));
        assert_eq!(unsat(&c), ["C"], "{other}");
    }
}

// ── Review of #761 (Fable): F1 and F3 ──────────────────────────────────────────

/// F1: `xsd:date` through a `DatatypeDefinition` alias (X1, X1b, B17) counts as `xsd:date`.
/// Before, each was satisfiable with `dropped` empty and certified.
#[test]
fn d4_a_date_alias_is_reported() {
    for (what, body) in [
        (
            "X1",
            "Declaration(Datatype(:myDate)) DatatypeDefinition(:myDate xsd:date) \
             DataPropertyRange(:p :myDate) DataPropertyRange(:p xsd:integer) \
             SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))",
        ),
        (
            "X1b",
            r#"Declaration(Datatype(:myDate)) DatatypeDefinition(:myDate DatatypeRestriction(xsd:date xsd:minInclusive "2020-01-01"^^xsd:date))
            DataPropertyRange(:p :myDate) DataPropertyRange(:p xsd:integer)
            SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))"#,
        ),
        (
            "B17",
            "Declaration(Datatype(:myDate)) DatatypeDefinition(:myDate xsd:date) \
             SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p :myDate) \
             DataAllValuesFrom(:p xsd:integer)))",
        ),
        (
            "alias of an alias",
            "Declaration(Datatype(:a)) Declaration(Datatype(:b)) \
             DatatypeDefinition(:a xsd:date) DatatypeDefinition(:b :a) \
             DataPropertyRange(:p :b) DataPropertyRange(:p xsd:integer) \
             SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))",
        ),
        (
            "c6 complement",
            "Declaration(Datatype(:a)) DatatypeDefinition(:a DataComplementOf(xsd:date)) \
             DataPropertyRange(:p :a) DataPropertyRange(:p xsd:integer) \
             SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))",
        ),
        (
            "c7 literal only",
            r#"Declaration(Datatype(:a)) DatatypeDefinition(:a DataOneOf("2020-01-01"^^xsd:date))
            DataPropertyRange(:p :a) DataPropertyRange(:p xsd:integer)
            SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal))"#,
        ),
        (
            "c8 use before definition",
            "DataPropertyRange(:p :a) DataPropertyRange(:p xsd:integer) \
             SubClassOf(:C DataSomeValuesFrom(:p rdfs:Literal)) \
             DatatypeDefinition(:a xsd:date) Declaration(Datatype(:a))",
        ),
    ] {
        let c = classify(body);
        assert!(!c.completeness_guaranteed(), "{what}: certified");
        assert!(
            dropped_keys(&c).iter().any(|k| k.contains(DATE_LABEL)),
            "{what}: {:?}",
            c.stats().dropped
        );
    }
}

/// F3 (`HermiT`-adjudicated in the review): exclusive bounds, a year boundary, and 1900
/// (not a leap year) on both sides of the 28h rule.
#[test]
fn p10_the_28h_rule_at_boundaries() {
    let c = classify(
        r#"SubClassOf(:C DataSomeValuesFrom(:p DataIntersectionOf(xsd:dateTimeStamp DatatypeRestriction(xsd:dateTime xsd:minExclusive "2020-01-01T00:00:00"^^xsd:dateTime xsd:maxExclusive "2020-01-02T04:00:00"^^xsd:dateTime))))"#,
    );
    assert_eq!(unsat(&c), ["C"], "A04b exclusive 28h");
    for (what, min, max, empty) in [
        ("A05b", "2019-12-31T10:00:00", "2020-01-01T14:00:00", true),
        ("A07", "1900-02-28T00:00:00", "1900-03-01T04:00:00", true),
        ("A07b", "1900-02-28T00:00:00", "1900-03-01T04:00:01", false),
    ] {
        let c = classify(&dts_and_dt_range(min, max));
        let want: &[&str] = if empty { &["C"] } else { &[] };
        assert_eq!(unsat(&c), want, "{what}");
    }
}

// ── Delta review of #761: `rdf:langString` is outside the map too ───────────────

/// Every axiom using `rdf:langString`, directly or through an alias, is counted as
/// approximated, so its answers are never certified. The answers themselves are
/// unchanged: `C` stays unsat against `xsd:integer` (as `HermiT` says) and the `ABox`
/// `"abc"` stays inconsistent (RDF 1.1; `HermiT` says consistent).
#[test]
fn l3_langstring_is_reported_as_approximated() {
    let direct = format!(
        "DataPropertyRange(:p rdf:langString) DataPropertyRange(:p xsd:integer) {SOME_LIT}"
    );
    let alias = format!(
        "Declaration(Datatype(:a)) DatatypeDefinition(:a rdf:langString) \
         DataPropertyRange(:p :a) DataPropertyRange(:p xsd:integer) {SOME_LIT}"
    );
    for (what, body) in [("direct", direct), ("alias", alias)] {
        let c = classify(&body);
        assert_eq!(unsat(&c), ["C"], "{what}");
        assert!(!c.completeness_guaranteed(), "{what}: certified");
        assert!(
            dropped_keys(&c).contains(&format!("DataPropertyRange: {LANG_LABEL}")),
            "{what}: {:?}",
            c.stats().dropped
        );
    }
    let (ok, stats) = owl_dl_reasoner::is_consistent_with_stats(&onto(
        r#"DataPropertyRange(:p rdf:langString) DataPropertyAssertion(:p :i "abc")"#,
    ))
    .expect("consistency");
    assert!(!ok, "RDF 1.1 answer changed");
    assert!(
        stats.dropped_axioms > 0,
        "inconsistent with nothing reported"
    );
    // A language-tagged literal is an `rdf:PlainLiteral` value, in the map: not counted.
    let c = classify(r#"SubClassOf(:C DataHasValue(:p "a"@en))"#);
    assert!(c.stats().dropped.is_empty(), "{:?}", c.stats().dropped);
}
