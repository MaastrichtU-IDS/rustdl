//! #768: compare dateTime facets by instant and asserted values by identity.
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn ontology(body: &str) -> SetOntology<RcStr> {
    let source = format!(
        "Prefix(:=<http://example.org/>)
        Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(Declaration(DataProperty(:p)) Declaration(NamedIndividual(:a))
        Declaration(Class(:A)) ClassAssertion(:A :a) {body})"
    );
    read(
        &mut std::io::Cursor::new(source),
        ParserConfiguration::default(),
    )
    .expect("OFN")
    .0
}

fn consistent(body: &str) -> bool {
    let onto = ontology(body);
    let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
    assert!(ir.dropped.is_empty(), "{body}: {:?}", ir.dropped);
    owl_dl_reasoner::is_consistent(&onto).expect("consistent")
}

fn assertion(t: &str) -> String {
    format!(r#"DataPropertyAssertion(:p :a "{t}"^^xsd:dateTime)"#)
}

fn distinct(a: &str, b: &str) -> bool {
    consistent(&format!("{} Negative{}", assertion(a), assertion(b)))
}

#[test]
fn d14_and_calendar_rollover() {
    for zone in ["Z", "", "+05:30", "-14:00"] {
        assert!(!distinct(
            &format!("2026-01-01T24:00:00{zone}"),
            &format!("2026-01-02T00:00:00{zone}")
        ));
    }
    for (a, b) in [
        ("2024-02-28", "2024-02-29"),
        ("2000-02-29", "2000-03-01"),
        ("1900-02-28", "1900-03-01"),
        ("2025-12-31", "2026-01-01"),
    ] {
        assert!(!distinct(
            &format!("{a}T24:00:00.000Z"),
            &format!("{b}T00:00:00+00:00")
        ));
    }
}

#[test]
fn value_identity_includes_offset_and_fraction() {
    let utc = "2026-01-02T00:00:00Z";
    let east = "2026-01-02T01:00:00+01:00";
    assert!(distinct(utc, east));
    assert!(distinct(utc, "2026-01-02T00:00:00"));
    assert!(!distinct(utc, "2026-01-02T00:00:00-00:00"));
    assert!(!distinct(
        "2026-01-02T00:00:00.50Z",
        "2026-01-02T00:00:00.5Z"
    ));
    assert!(distinct(
        "2026-01-02T00:00:00.500000000000000001Z",
        "2026-01-02T00:00:00.5Z"
    ));
    assert!(!consistent(&format!(
        "FunctionalDataProperty(:p) {} {}",
        assertion(utc),
        assertion(east)
    )));
}

#[test]
fn w3c_contradicting_datetime_restrictions() {
    let accepts = |v: &str| {
        consistent(&format!(
            r#"
        SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:dateTime
          xsd:minInclusive "2008-07-08T20:44:11.656+01:00"^^xsd:dateTime
          xsd:maxInclusive "2008-10-08T20:44:11.656+01:00"^^xsd:dateTime)))
        SubClassOf(:A DataHasValue(:p "{v}"^^xsd:dateTime))"#
        ))
    };
    assert!(!accepts("2007-10-08T20:44:11.656+01:00"));
    assert!(accepts("2008-07-08T19:44:11.656Z"));
    assert!(accepts("2008-10-08T15:44:11.6560-04:00"));
    assert!(!accepts("2008-10-08T19:44:11.656000000000001Z"));
}

#[test]
fn mixed_timezone_order_is_strict_at_fourteen_hours() {
    let accepts = |bound: &str, v: &str| {
        consistent(&format!(
            r#"
        DataPropertyRange(:p DatatypeRestriction(xsd:dateTime xsd:minInclusive "{bound}"^^xsd:dateTime)) {}"#,
            assertion(v)
        ))
    };
    for (a, b) in [("Z", ""), ("", "Z")] {
        let bound = format!("2026-01-01T00:00:00{a}");
        assert!(!accepts(&bound, &format!("2026-01-01T14:00:00{b}")));
        assert!(accepts(&bound, &format!("2026-01-01T14:00:00.001{b}")));
    }
}

#[test]
fn malformed_values_stay_dropped() {
    for t in [
        "2026-01-01T24:01:00",
        "2026-01-01T24:00:01Z",
        "2026-01-01T24:00:00.001Z",
        "2026-02-29T24:00:00",
        "2026-12-31T23:59:60Z",
        "2026-01-01T00:00:00+14:01",
        "2026-01-01T00:00:00-01:60",
        "2026-01-01T00:00:00.Z",
        "2026-01-01T00:00:00+1:00",
    ] {
        let ir =
            owl_dl_core::InternalOntology::try_from(&ontology(&assertion(t))).expect("convert");
        assert_eq!(ir.dropped.total(), 1, "{t}");
    }
}

#[test]
fn same_instant_different_offsets_at_exclusive_boundary() {
    let range = r#"DataPropertyRange(:p DatatypeRestriction(xsd:dateTime
        xsd:maxExclusive "2026-01-02T00:00:00Z"^^xsd:dateTime))"#;
    let value = assertion("2026-01-01T19:00:00-05:00");
    assert!(!consistent(&format!("{range} {value}")));
    assert!(consistent(&format!(
        "{} {value}",
        range.replace("Exclusive", "Inclusive")
    )));
}

#[test]
fn zoned_and_local_points_meet_datetimestamp_differently() {
    let range = "DataPropertyRange(:p xsd:dateTimeStamp)";
    let local = "2026-01-01T12:00:00.01";
    assert!(!consistent(&format!("{range} {}", assertion(local))));
    assert!(consistent(&format!(
        "{range} {}",
        assertion(&format!("{local}Z"))
    )));
}

#[test]
fn old_enumerations_exclude_zoned_and_fractional_points() {
    let range = r#"DataPropertyRange(:p DataOneOf("2026-01-01T00:00:00"^^xsd:dateTime "2026-01-01T00:00:01"^^xsd:dateTime))"#;
    for (suffix, ok) in [("", true), ("Z", false), (".5", false)] {
        let value = format!("2026-01-01T00:00:00{suffix}");
        assert_eq!(consistent(&format!("{range} {}", assertion(&value))), ok);
        assert_eq!(
            consistent(&format!(
                r#"{range} SubClassOf(:A DataHasValue(:p "{value}"^^xsd:dateTime))"#
            )),
            ok
        );
    }
}

#[test]
fn mixed_three_way_intersection_is_signalled() {
    let bounds = r#"DataPropertyRange(:p DatatypeRestriction(xsd:dateTime xsd:minInclusive "2026-01-01T00:00:00.5"^^xsd:dateTime))
 DataPropertyRange(:p DatatypeRestriction(xsd:dateTime xsd:maxInclusive "2026-01-01T20:00:00"^^xsd:dateTime))"#;
    for filler in [
        "xsd:dateTimeStamp",
        r#"DatatypeRestriction(xsd:dateTime xsd:minInclusive "2026-01-01T00:00:00Z"^^xsd:dateTime xsd:maxInclusive "2026-01-01T20:00:00Z"^^xsd:dateTime)"#,
    ] {
        for (p, hierarchy) in [
            (":p", ""),
            (
                ":q",
                "Declaration(DataProperty(:q)) SubDataPropertyOf(:q :p)",
            ),
        ] {
            let onto = ontology(&format!(
                "{bounds} {hierarchy} SubClassOf(:A DataSomeValuesFrom({p} {filler}))"
            ));
            let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
            assert!(!ir.dropped.is_empty(), "{p} {filler}");
            let result = owl_dl_reasoner::classify_top_down_with_timeout(
                &onto,
                std::time::Duration::from_secs(10),
            )
            .expect("classify");
            assert!(!result.completeness_guaranteed());
        }
    }
}

#[test]
fn fractional_cover_reports_split_risk() {
    let interval = |lo: &str, hi: &str| {
        format!(
            r#"DatatypeRestriction(xsd:dateTime xsd:minInclusive "2026-01-01T00:00:0{lo}"^^xsd:dateTime xsd:maxInclusive "2026-01-01T00:00:0{hi}"^^xsd:dateTime)"#
        )
    };
    let onto = ontology(&format!(
        "SubClassOf(:A DataSomeValuesFrom(:p {})) SubClassOf(:A DataAllValuesFrom(:p DataComplementOf({}))) SubClassOf(:A DataAllValuesFrom(:p DataComplementOf({})))",
        interval("0.5", "1.5"),
        interval("0.5", "1.2"),
        interval("1.1", "1.5")
    ));
    let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
    assert!(owl_dl_core::convert::data_case_split_risk(&ir));
}

#[test]
fn separate_properties_do_not_trigger_combination_warning() {
    let onto = ontology(
        r#"Declaration(DataProperty(:q)) Declaration(DataProperty(:r))
    DataPropertyRange(:p DatatypeRestriction(xsd:dateTime xsd:minInclusive "2026-01-01T00:00:00.5"^^xsd:dateTime))
    DataPropertyRange(:q DatatypeRestriction(xsd:dateTime xsd:maxInclusive "2026-01-01T20:00:00"^^xsd:dateTime))
    DataPropertyRange(:r xsd:dateTimeStamp)"#,
    );
    let ir = owl_dl_core::InternalOntology::try_from(&onto).expect("convert");
    assert!(ir.dropped.is_empty());
    assert!(!owl_dl_core::convert::data_case_split_risk(&ir));
}

#[test]
fn enumeration_excludes_zoned_class_filler_without_an_instance() {
    let onto = ontology(
        r#"Declaration(Class(:C))
 DataPropertyRange(:p DataOneOf("2026-01-01T00:00:00"^^xsd:dateTime))
 SubClassOf(:C DataHasValue(:p "2026-01-01T00:00:00Z"^^xsd:dateTime))"#,
    );
    assert!(!owl_dl_reasoner::is_class_satisfiable(&onto, "http://example.org/C").expect("sat"));
}
