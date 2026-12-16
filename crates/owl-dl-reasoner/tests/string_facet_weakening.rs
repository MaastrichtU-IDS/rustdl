//! #722: axioms using a facet-restricted `xsd:string` are kept weakened to `xsd:string`
//! where that is sound by polarity, and datatype definitions are substituted at their use
//! sites. Every expectation below was adjudicated with `HermiT`
//! (`~/rustdl/sweeps/assurance/722/run1.txt`). The `*_not_weakened` / `*_flips_polarity`
//! tests are the negatives: a wrong polarity makes them report a false unsat or a false
//! subsumption.
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::Classification;
use std::io::Cursor;
use std::time::Duration;

/// The flag is read from the environment during conversion; one test sets it.
static ENV_MUTEX: std::sync::Mutex<()> = std::sync::Mutex::new(());

const NS: &str = "http://example.org/";

fn classify(src: &str) -> Classification {
    let mut reader = Cursor::new(src.to_string());
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(10))
        .expect("classify")
}

/// Whether `src` is consistent, under the same lock as `check`.
fn consistent(src: &str) -> bool {
    let _g = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut reader = Cursor::new(src.to_string());
    let (onto, _): (SetOntology<RcStr>, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    owl_dl_reasoner::is_consistent(&onto).expect("consistency")
}

/// Classify `src` and check the unsat set is exactly `unsat`, each `(sub, sup, holds)`,
/// and that nothing was cut.
fn check(src: &str, unsat: &[&str], subs: &[(&str, &str, bool)]) -> Classification {
    let _g = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let c = classify(src);
    let mut got: Vec<String> = c
        .unsatisfiable_classes()
        .iter()
        .filter_map(|s| s.strip_prefix(NS).map(str::to_string))
        .collect();
    got.sort();
    assert_eq!(got, unsat, "unsatisfiable classes");
    for (a, b, holds) in subs {
        assert_eq!(
            c.is_subclass(&format!("{NS}{a}"), &format!("{NS}{b}")),
            *holds,
            "{a} ⊑ {b}"
        );
    }
    assert_eq!(c.stats().timed_out_pairs, 0, "nothing may be cut");
    c
}

#[test]
fn reporter_reproducer_person_is_unsat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p01_repro>
Declaration(Class(:Person))
Declaration(DataProperty(:birthDate))
Declaration(Datatype(:date))
DatatypeDefinition(:date DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
DataPropertyRange(:birthDate :date)
SubClassOf(:Person DataSomeValuesFrom(:birthDate xsd:integer))
)
"#,
        &["Person"],
        &[],
    );
}

#[test]
fn pattern_range_with_a_string_value_stays_sat() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n01_range_plus_some_string>
Declaration(Class(:A))
Declaration(DataProperty(:p))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn subclass_side_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n02_lhs>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn object_complement_flips_polarity() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n03_obj_compl>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A ObjectComplementOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn data_complement_flips_polarity() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n04_data_compl>
Declaration(Class(:A))
Declaration(DataProperty(:p))
DataPropertyRange(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn equivalence_sufficient_direction_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n05_equiv_sufficient>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn data_max_range_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n06_data_max>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A DataMaxCardinality(0 :p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn data_exact_range_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n07_data_exact>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A DataExactCardinality(0 :p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn disjoint_classes_are_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n08_disjoint>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
DisjointClasses(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) :B)
SubClassOf(:A ObjectIntersectionOf(:B DataSomeValuesFrom(:p xsd:string)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn named_datatype_used_negatively_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n09_named_negative>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
SubClassOf(DataSomeValuesFrom(:p :d) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn named_datatype_kept_where_positive_dropped_where_negative() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n10_named_both_polarities>
Declaration(Class(:A))
Declaration(Class(:P))
Declaration(DataProperty(:p))
Declaration(DataProperty(:q))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
DataPropertyRange(:q :d)
SubClassOf(DataSomeValuesFrom(:p :d) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
SubClassOf(:P DataSomeValuesFrom(:q xsd:integer))
)
"#,
        &["P"],
        &[],
    );
}

#[test]
fn object_max_filler_flips_polarity() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n11_obj_max_filler>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectMaxCardinality(0 :r DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))))
SubClassOf(:A ObjectSomeValuesFrom(:r DataSomeValuesFrom(:p xsd:string)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn double_complement_on_the_subclass_side_stays_negative() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n12_double_compl_lhs>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(ObjectComplementOf(ObjectComplementOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn object_exact_filler_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n13_obj_exact_filler>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectExactCardinality(0 :r DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))))
SubClassOf(:A ObjectSomeValuesFrom(:r DataSomeValuesFrom(:p xsd:string)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn union_on_the_subclass_side_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n14_union_lhs>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:X))
Declaration(DataProperty(:p))
SubClassOf(ObjectUnionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) :X) :B)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn length_facet_on_the_subclass_side_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n15_max_length_lhs>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:maxLength "3"^^xsd:integer)) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn universal_restriction_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p02_all>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) DataSomeValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn direct_pattern_range_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p03_range_direct>
Declaration(Class(:A))
Declaration(DataProperty(:p))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn pattern_inside_an_intersection_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p04_inter_range>
Declaration(Class(:A))
Declaration(DataProperty(:p))
DataPropertyRange(:p DataIntersectionOf(DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}") xsd:string))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn equivalence_necessary_direction_is_kept() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p06_equiv_necessary>
Declaration(Class(:A))
Declaration(DataProperty(:p))
EquivalentClasses(:A ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) DataAllValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn named_datatype_under_a_universal_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p07_named_all>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
SubClassOf(:A ObjectIntersectionOf(DataAllValuesFrom(:p :d) DataSomeValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn object_property_range_class_is_positive() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p08_obj_range>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(ObjectProperty(:r))
ObjectPropertyRange(:r DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A ObjectSomeValuesFrom(:r DataAllValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn object_property_domain_class_is_positive() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p09_obj_domain>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(ObjectProperty(:r))
ObjectPropertyDomain(:r DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))
SubClassOf(:A ObjectIntersectionOf(ObjectSomeValuesFrom(:r owl:Thing) DataAllValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn data_min_range_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p10_data_min>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A ObjectIntersectionOf(DataMinCardinality(1 :p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) DataAllValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn double_complement_on_the_superclass_side_is_positive() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p11_double_compl_rhs>
Declaration(Class(:A))
Declaration(DataProperty(:p))
SubClassOf(:A ObjectComplementOf(ObjectComplementOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))))
SubClassOf(:A DataAllValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn union_on_the_superclass_side_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p12_union_super>
Declaration(Class(:A))
Declaration(Class(:X))
Declaration(DataProperty(:p))
SubClassOf(:A ObjectUnionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")) :X))
SubClassOf(:A DataAllValuesFrom(:p xsd:integer))
)
"#,
        &[],
        &[("A", "X", true)],
    );
}

#[test]
fn complement_under_an_object_max_is_positive() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p13_max_filler_flip>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectMaxCardinality(0 :r ObjectComplementOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}")))))
SubClassOf(:A ObjectSomeValuesFrom(:r DataAllValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn length_facets_are_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p14_max_length>
Declaration(Class(:A))
Declaration(DataProperty(:p))
DataPropertyRange(:p DatatypeRestriction(xsd:string xsd:minLength "1"^^xsd:integer xsd:maxLength "3"^^xsd:integer))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn exact_definition_substituted_in_a_range() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/e01_def_range>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d xsd:integer)
DataPropertyRange(:p :d)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn exact_definition_substituted_on_the_subclass_side() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/e02_def_lhs>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d xsd:integer)
SubClassOf(DataSomeValuesFrom(:p :d) :B)
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
",
        &[],
        &[("A", "B", true)],
    );
}

#[test]
fn exact_definition_on_the_subclass_side_control() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/e03_def_lhs_control>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d xsd:integer)
SubClassOf(DataSomeValuesFrom(:p :d) :B)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn exact_definition_substituted_in_an_equivalence() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/e04_def_equiv>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d DataOneOf("a" "b"))
EquivalentClasses(:B DataSomeValuesFrom(:p :d))
SubClassOf(:A DataSomeValuesFrom(:p DataOneOf("a")))
)
"#,
        &[],
        &[("A", "B", true)],
    );
}

#[test]
fn exact_definition_in_an_equivalence_control() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/e05_def_equiv_control>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d DataOneOf("a" "b"))
EquivalentClasses(:B DataSomeValuesFrom(:p :d))
SubClassOf(:A DataSomeValuesFrom(:p DataOneOf("c")))
)
"#,
        &[],
        &[("A", "B", false)],
    );
}

const REPRO: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p01_repro>
Declaration(Class(:Person))
Declaration(DataProperty(:birthDate))
Declaration(Datatype(:date))
DatatypeDefinition(:date DatatypeRestriction(xsd:string xsd:pattern "[0-9]{4}-[0-9]{2}-[0-9]{2}"))
DataPropertyRange(:birthDate :date)
SubClassOf(:Person DataSomeValuesFrom(:birthDate xsd:integer))
)
"#;

/// #722 (stage 2a) FLIPPED: the reproducer's pattern now has an exact key, so the definition
/// is substituted and kept exactly at its one use: nothing is dropped and nothing
/// approximated, and the answer is certified (one string-language key, disjoint from
/// `xsd:integer` by datatype, raises no case-split risk). Before stage 2a this asserted the
/// approximation; that case is now pinned below with a pattern that has no exact key.
#[test]
fn reporter_reproducer_is_exact() {
    let c = check(REPRO, &["Person"], &[]);
    assert!(
        c.stats().dropped.by_kind().is_empty(),
        "{:?}",
        c.stats().dropped
    );
    assert!(c.completeness_guaranteed());
}

/// D10: a pattern with no exact key (its minimal automaton needs 2^15 states, over the
/// compile budget) is still weakened, so the answer is not certified complete, and
/// `dropped` names the approximation (not "unsupported data range").
#[test]
fn reporter_reproducer_signals_the_approximation() {
    let src = REPRO.replace("[0-9]{4}-[0-9]{2}-[0-9]{2}", "[01]*0[01]{15}");
    let c = check(&src, &["Person"], &[]);
    assert!(!c.completeness_guaranteed());
    let dropped = c.stats().dropped;
    let keys: Vec<&str> = dropped.by_kind().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "DataPropertyRange: approximated (string facet → xsd:string)",
            "DatatypeDefinition: approximated (string facet → xsd:string)",
        ]
    );
}

/// Control: with the pass off the axioms drop as before and the unsat is missed.
#[test]
fn reproducer_is_missed_with_the_pass_off() {
    let _g = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // SAFETY: every test in this file holds `ENV_MUTEX` while it reads the environment.
    #[allow(unsafe_code)]
    unsafe {
        std::env::set_var("RUSTDL_STRING_FACET_WEAKENING", "0");
    };
    let c = classify(REPRO);
    #[allow(unsafe_code)]
    unsafe {
        std::env::remove_var("RUSTDL_STRING_FACET_WEAKENING");
    };
    assert!(c.unsatisfiable_classes().is_empty());
    assert!(
        c.stats()
            .dropped
            .by_kind()
            .contains_key("DataPropertyRange: unsupported data range")
    );
}

// #723 review: Fable's end-to-end canaries for the roots the first set did not reach
// (`DisjointUnion`, `ClassAssertion`, `DataPropertyDomain`, an inverse `∀`, a definition
// chain) and the salvage regression (F1). Expectations adjudicated with `HermiT`.

#[test]
fn disjoint_union_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n01_disjoint_union>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:U))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
DisjointUnion(:U DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")) :B)
SubClassOf(:A ObjectIntersectionOf(:B DataSomeValuesFrom(:p xsd:string)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn data_property_domain_complement_flips_polarity() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n03_dpdomain_compl>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:q))
Declaration(DataProperty(:string))
DataPropertyDomain(:p ObjectComplementOf(DataSomeValuesFrom(:q DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))))
SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:p xsd:string) DataSomeValuesFrom(:q xsd:string)))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn definition_under_a_data_complement_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n12_def_compl_range>
Declaration(Class(:A))
Declaration(Datatype(:d))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
DataPropertyRange(:p DataComplementOf(:d))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn negative_use_through_a_definition_chain_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n13_def_chain_compl_range>
Declaration(Class(:A))
Declaration(Datatype(:d))
Declaration(Datatype(:e))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
DatatypeDefinition(:e DataComplementOf(:d))
DataPropertyRange(:p :e)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[],
    );
}

#[test]
fn inverse_universal_on_the_subclass_side_is_not_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n14_all_inverse_lhs>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(ObjectProperty(:r))
Declaration(DataProperty(:string))
SubClassOf(ObjectAllValuesFrom(ObjectInverseOf(:r) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))) :B)
SubClassOf(:A ObjectAllValuesFrom(ObjectInverseOf(:r) DataAllValuesFrom(:p xsd:string)))
)
"#,
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn inverse_universal_on_the_superclass_side_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p01_all_inverse>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:integer))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(ObjectProperty(:r))
Declaration(DataProperty(:string))
SubClassOf(:A ObjectAllValuesFrom(ObjectInverseOf(:r) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))))
SubClassOf(:B ObjectIntersectionOf(DataAllValuesFrom(:p xsd:integer) ObjectSomeValuesFrom(:r :A)))
)
"#,
        &["B"],
        &[],
    );
}

#[test]
fn definition_chain_on_the_subclass_side_double_flip_is_weakened() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p04_def_chain_lhs>
Declaration(Class(:A))
Declaration(Class(:Nothing))
Declaration(Datatype(:d))
Declaration(Datatype(:e))
Declaration(DataProperty(:integer))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
DatatypeDefinition(:e DataComplementOf(:d))
SubClassOf(DataSomeValuesFrom(:p :e) owl:Nothing)
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn data_property_domain_class_is_positive() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p06_dpdomain>
Declaration(Class(:A))
Declaration(DataProperty(:integer))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:q))
Declaration(DataProperty(:string))
DataPropertyDomain(:q DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
SubClassOf(:A ObjectIntersectionOf(DataSomeValuesFrom(:q xsd:string) DataSomeValuesFrom(:p xsd:integer)))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn split_equivalence_keeps_the_salvaged_conjuncts() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p14_salvage3>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:q))
Declaration(DataProperty(:string))
Declaration(DataProperty(:token))
EquivalentClasses(:A ObjectIntersectionOf(:B DataSomeValuesFrom(:q DatatypeRestriction(xsd:token xsd:pattern "a"))) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
)
"#,
        &[],
        &[("A", "B", true)],
    );
}

#[test]
fn class_assertion_complement_flips_polarity() {
    assert!(consistent(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n02_cassert_compl>
Declaration(Class(:A))
Declaration(NamedIndividual(:a))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
ClassAssertion(ObjectComplementOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))) :a)
DataPropertyAssertion(:p :a "abc")
ClassAssertion(:A :a)
)
"#
    ));
}

#[test]
fn class_assertion_data_max_is_not_weakened() {
    assert!(consistent(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n20_cassert_max>
Declaration(Class(:A))
Declaration(NamedIndividual(:a))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
ClassAssertion(DataMaxCardinality(0 :p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")) :a)
DataPropertyAssertion(:p :a "abc")
ClassAssertion(:A :a)
)
"#
    ));
}

#[test]
fn class_assertion_universal_is_weakened() {
    assert!(!consistent(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p05_cassert_all>
Declaration(Class(:A))
Declaration(NamedIndividual(:a))
Declaration(DataProperty(:integer))
Declaration(DataProperty(:p))
Declaration(DataProperty(:pattern))
Declaration(DataProperty(:string))
ClassAssertion(DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")) :a)
DataPropertyAssertion(:p :a "5"^^xsd:integer)
ClassAssertion(:A :a)
)
"#
    ));
}

/// F2: `d_i ≡ DataUnionOf(d_(i+1), DataIntersectionOf(d_(i+1), xsd:integer))` doubles at
/// each level, so substituting all 27 levels is `2^27` nodes (it ran out of memory before
/// the budget). Past `EXPANSION_BUDGET` the range axiom drops as on main, fast, and its
/// definitions are labelled "not substituted".
#[test]
fn an_exponential_definition_chain_hits_the_budget_and_drops() {
    let start = std::time::Instant::now();
    let c = check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/blow>
Declaration(Datatype(:d0))
Declaration(Datatype(:d1))
Declaration(Datatype(:d2))
Declaration(Datatype(:d3))
Declaration(Datatype(:d4))
Declaration(Datatype(:d5))
Declaration(Datatype(:d6))
Declaration(Datatype(:d7))
Declaration(Datatype(:d8))
Declaration(Datatype(:d9))
Declaration(Datatype(:d10))
Declaration(Datatype(:d11))
Declaration(Datatype(:d12))
Declaration(Datatype(:d13))
Declaration(Datatype(:d14))
Declaration(Datatype(:d15))
Declaration(Datatype(:d16))
Declaration(Datatype(:d17))
Declaration(Datatype(:d18))
Declaration(Datatype(:d19))
Declaration(Datatype(:d20))
Declaration(Datatype(:d21))
Declaration(Datatype(:d22))
Declaration(Datatype(:d23))
Declaration(Datatype(:d24))
Declaration(Datatype(:d25))
Declaration(Datatype(:d26))
Declaration(Datatype(:d27))
DatatypeDefinition(:d0 DataUnionOf(:d1 DataIntersectionOf(:d1 xsd:integer)))
DatatypeDefinition(:d1 DataUnionOf(:d2 DataIntersectionOf(:d2 xsd:integer)))
DatatypeDefinition(:d2 DataUnionOf(:d3 DataIntersectionOf(:d3 xsd:integer)))
DatatypeDefinition(:d3 DataUnionOf(:d4 DataIntersectionOf(:d4 xsd:integer)))
DatatypeDefinition(:d4 DataUnionOf(:d5 DataIntersectionOf(:d5 xsd:integer)))
DatatypeDefinition(:d5 DataUnionOf(:d6 DataIntersectionOf(:d6 xsd:integer)))
DatatypeDefinition(:d6 DataUnionOf(:d7 DataIntersectionOf(:d7 xsd:integer)))
DatatypeDefinition(:d7 DataUnionOf(:d8 DataIntersectionOf(:d8 xsd:integer)))
DatatypeDefinition(:d8 DataUnionOf(:d9 DataIntersectionOf(:d9 xsd:integer)))
DatatypeDefinition(:d9 DataUnionOf(:d10 DataIntersectionOf(:d10 xsd:integer)))
DatatypeDefinition(:d10 DataUnionOf(:d11 DataIntersectionOf(:d11 xsd:integer)))
DatatypeDefinition(:d11 DataUnionOf(:d12 DataIntersectionOf(:d12 xsd:integer)))
DatatypeDefinition(:d12 DataUnionOf(:d13 DataIntersectionOf(:d13 xsd:integer)))
DatatypeDefinition(:d13 DataUnionOf(:d14 DataIntersectionOf(:d14 xsd:integer)))
DatatypeDefinition(:d14 DataUnionOf(:d15 DataIntersectionOf(:d15 xsd:integer)))
DatatypeDefinition(:d15 DataUnionOf(:d16 DataIntersectionOf(:d16 xsd:integer)))
DatatypeDefinition(:d16 DataUnionOf(:d17 DataIntersectionOf(:d17 xsd:integer)))
DatatypeDefinition(:d17 DataUnionOf(:d18 DataIntersectionOf(:d18 xsd:integer)))
DatatypeDefinition(:d18 DataUnionOf(:d19 DataIntersectionOf(:d19 xsd:integer)))
DatatypeDefinition(:d19 DataUnionOf(:d20 DataIntersectionOf(:d20 xsd:integer)))
DatatypeDefinition(:d20 DataUnionOf(:d21 DataIntersectionOf(:d21 xsd:integer)))
DatatypeDefinition(:d21 DataUnionOf(:d22 DataIntersectionOf(:d22 xsd:integer)))
DatatypeDefinition(:d22 DataUnionOf(:d23 DataIntersectionOf(:d23 xsd:integer)))
DatatypeDefinition(:d23 DataUnionOf(:d24 DataIntersectionOf(:d24 xsd:integer)))
DatatypeDefinition(:d24 DataUnionOf(:d25 DataIntersectionOf(:d25 xsd:integer)))
DatatypeDefinition(:d25 DataUnionOf(:d26 DataIntersectionOf(:d26 xsd:integer)))
DatatypeDefinition(:d26 DataUnionOf(:d27 DataIntersectionOf(:d27 xsd:integer)))
DatatypeDefinition(:d27 xsd:integer)
Declaration(DataProperty(:p))
Declaration(Class(:A))
DataPropertyRange(:p :d0)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
    assert!(
        start.elapsed() < Duration::from_secs(20),
        "took {:?}",
        start.elapsed()
    );
    let dropped = c.stats().dropped;
    assert_eq!(
        dropped
            .by_kind()
            .get("DataPropertyRange: unsupported data range"),
        Some(&1)
    );
    assert_eq!(
        dropped.by_kind().get("DatatypeDefinition: not substituted"),
        Some(&28)
    );
}

/// F4: a definition no axiom uses is labelled "not used", still in `dropped`.
#[test]
fn an_unused_definition_is_labelled_not_used() {
    let c = check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/unused>
Declaration(Class(:A))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[0-9]+"))
SubClassOf(:A owl:Thing)
)
"#,
        &[],
        &[],
    );
    assert!(!c.completeness_guaranteed());
    assert_eq!(
        c.stats()
            .dropped
            .by_kind()
            .get("DatatypeDefinition: not used"),
        Some(&1)
    );
}

// #722 PR0: the six derived string types (`xsd:normalizedString`, `token`, `language`,
// `Name`, `NCName`, `NMTOKEN`), bare or with string facets, are weakened to `xsd:string`
// at positive occurrences. Every expectation below was adjudicated with `HermiT`
// (`~/rustdl/sweeps/bugfix/722/db/can/`, 28 of 28 agree). The `derived_n*` tests are the
// negatives (a wrong polarity gives a false unsat or subsumption); `derived_n11`–`n15`
// check that derived-type literals are still string values; `derived_p*` are the gains.

#[test]
fn derived_n01_range_plus_some_string() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n01_range_plus_some_string>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:language)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n02_lhs() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n02_lhs>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(DataSomeValuesFrom(:p xsd:token) :B)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn derived_n03_obj_complement() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n03_obj_complement>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A ObjectComplementOf(DataSomeValuesFrom(:p xsd:Name)))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n04_data_max() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n04_data_max>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataMaxCardinality(0 :p xsd:NCName))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n05_data_complement_range() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n05_data_complement_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p DataComplementOf(xsd:NMTOKEN))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n06_equiv_sufficient() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n06_equiv_sufficient>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:token))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn derived_n07_facet_lhs() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n07_facet_lhs>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:maxLength "3"^^xsd:integer)) :B)
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
"#,
        &[],
        &[("A", "B", false)],
    );
}

#[test]
fn derived_n08_data_exact() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n08_data_exact>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataExactCardinality(1 :p xsd:normalizedString))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n09_obj_max_filler() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n09_obj_max_filler>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
Declaration(ObjectProperty(:r))
SubClassOf(:A ObjectMaxCardinality(0 :r DataSomeValuesFrom(:p xsd:language)))
SubClassOf(:A ObjectSomeValuesFrom(:r DataSomeValuesFrom(:p xsd:string)))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n10_disjoint() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n10_disjoint>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DisjointClasses(:A DataSomeValuesFrom(:p xsd:token))
SubClassOf(:A DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[],
    );
}

#[test]
fn derived_n11_token_literal_in_token_range() {
    const SRC: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n11_token_literal_in_token_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:token)
ClassAssertion(:A :i)
DataPropertyAssertion(:p :i "abc"^^xsd:token)
)
"#;
    check(SRC, &[], &[]);
    assert!(consistent(SRC));
}

#[test]
fn derived_n12_token_literal_in_string_range() {
    const SRC: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n12_token_literal_in_string_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:string)
ClassAssertion(:A :i)
DataPropertyAssertion(:p :i "abc"^^xsd:token)
)
"#;
    check(SRC, &[], &[]);
    assert!(consistent(SRC));
}

#[test]
fn derived_n13_language_literal_in_language_range() {
    const SRC: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n13_language_literal_in_language_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:language)
ClassAssertion(:A :i)
DataPropertyAssertion(:p :i "en"^^xsd:language)
)
"#;
    check(SRC, &[], &[]);
    assert!(consistent(SRC));
}

#[test]
fn derived_n14_string_literal_in_name_range() {
    const SRC: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n14_string_literal_in_name_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:Name)
ClassAssertion(:A :i)
DataPropertyAssertion(:p :i "abc")
)
"#;
    check(SRC, &[], &[]);
    assert!(consistent(SRC));
}

#[test]
fn derived_n15_token_oneof_in_token_range() {
    const SRC: &str = r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n15_token_oneof_in_token_range>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:token)
SubClassOf(:A DataSomeValuesFrom(:p DataOneOf("abc"^^xsd:token)))
)
"#;
    check(SRC, &[], &[]);
    assert!(consistent(SRC));
}

#[test]
fn derived_p01_language_range_vs_integer() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p01_language_range_vs_integer>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:language)
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p02_nmtoken_facet_range_vs_boolean() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p02_nmtoken_facet_range_vs_boolean>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p DatatypeRestriction(xsd:NMTOKEN xsd:maxLength "5"^^xsd:integer))
SubClassOf(:A DataSomeValuesFrom(:p xsd:boolean))
)
"#,
        &["A"],
        &[],
    );
}

#[test]
fn derived_p03_some_normalized_vs_all_integer() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p03_some_normalized_vs_all_integer>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataSomeValuesFrom(:p xsd:normalizedString))
SubClassOf(:A DataAllValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p04_all_ncname_vs_some_datetime() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p04_all_ncname_vs_some_datetime>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataAllValuesFrom(:p xsd:NCName))
SubClassOf(:A DataSomeValuesFrom(:p xsd:dateTime))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p05_min_name_vs_all_integer() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p05_min_name_vs_all_integer>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataMinCardinality(1 :p xsd:Name))
SubClassOf(:A DataAllValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p06_some_token_subsumed_by_some_string() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p06_some_token_subsumed_by_some_string>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataSomeValuesFrom(:p xsd:token))
EquivalentClasses(:B DataSomeValuesFrom(:p xsd:string))
)
",
        &[],
        &[("A", "B", true)],
    );
}

#[test]
fn derived_p07_token_range_vs_all_not_string() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p07_token_range_vs_all_not_string>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p xsd:token)
SubClassOf(:A DataAllValuesFrom(:p DataComplementOf(xsd:string)))
SubClassOf(:A DataSomeValuesFrom(:p rdfs:Literal))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p08_definition_of_derived() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p08_definition_of_derived>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
Declaration(Datatype(:d))
DatatypeDefinition(:d xsd:token)
DataPropertyRange(:p :d)
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p09_equiv_necessary() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p09_equiv_necessary>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
EquivalentClasses(:A ObjectIntersectionOf(:B DataSomeValuesFrom(:p xsd:language)))
SubClassOf(:A DataAllValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p10_double_complement_sup() {
    check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p10_double_complement_sup>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A ObjectComplementOf(ObjectComplementOf(DataSomeValuesFrom(:p xsd:token))))
SubClassOf(:A DataAllValuesFrom(:p xsd:decimal))
)
",
        &["A"],
        &[],
    );
}

#[test]
fn derived_p12_class_assertion_inconsistent() {
    assert!(!consistent(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p12_class_assertion_inconsistent>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
ClassAssertion(DataSomeValuesFrom(:p xsd:language) :i)
DataPropertyRange(:p xsd:integer)
)
"
    ));
}

#[test]
fn derived_p13_mixed_string_facet_and_derived() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/p13_mixed_string_facet_and_derived>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
DataPropertyRange(:p DataIntersectionOf(xsd:token DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
}

/// #722 stage 2b: the derived types are exact keys, so this ontology (PR0's D10 case for a
/// derived type) now loses nothing: the definition is substituted and kept exactly.
#[test]
fn derived_types_are_exact() {
    let c = check(
        r"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/derived_d10>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d xsd:token)
DataPropertyRange(:p :d)
DataPropertyDomain(:p DataSomeValuesFrom(:p xsd:language))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
",
        &["A"],
        &[],
    );
    assert!(
        c.stats().dropped.by_kind().is_empty(),
        "{:?}",
        c.stats().dropped
    );
}

/// D10 for a derived type: when the gain comes from a weakened range (a derived base
/// restricted by a pattern over the compile budget), it is not certified complete, and
/// `dropped` names the base that was replaced.
#[test]
fn derived_weakening_signals_the_base() {
    let c = check(
        r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/derived_d10>
Declaration(Class(:A))
Declaration(DataProperty(:p))
Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:token xsd:pattern "[ab]*a[ab]{15}"))
DataPropertyRange(:p :d)
DataPropertyDomain(:p DataSomeValuesFrom(:p DatatypeRestriction(xsd:language xsd:pattern "[ab]*a[ab]{15}")))
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
"#,
        &["A"],
        &[],
    );
    assert!(!c.completeness_guaranteed());
    let dropped = c.stats().dropped;
    let keys: Vec<&str> = dropped.by_kind().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "DataPropertyDomain: approximated (xsd:language facet → xsd:string)",
            "DataPropertyRange: approximated (xsd:token facet → xsd:string)",
            "DatatypeDefinition: approximated (xsd:token facet → xsd:string)",
        ]
    );
}

/// An exact cardinality is both positive and negative, so it is not weakened: `=1 p.token`
/// with the non-token `" b"` is satisfiable (`HermiT`), `=1 p.string` with two strings is not.
#[test]
fn derived_n16_exact_discriminating() {
    check(
        r#"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n16_exact_discriminating>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
SubClassOf(:A DataExactCardinality(1 :p xsd:token))
SubClassOf(:A DataSomeValuesFrom(:p DataOneOf("a")))
SubClassOf(:A DataSomeValuesFrom(:p DataOneOf(" b")))
)
"#,
        &[],
        &[],
    );
}

/// #725 review F1: `:token` is a custom datatype that only shares `xsd:token`'s local name.
/// Its value space is unconstrained, so `A` is satisfiable (`HermiT` with
/// `--ignoreUnsupportedDatatypes`; it rejects the datatype otherwise), and the range drops
/// as unsupported rather than being weakened.
#[test]
fn derived_n17_lookalike_token() {
    let c = check(
        r"Prefix(:=<http://example.org/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://example.org/n17_lookalike_token>
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i))
Declaration(Datatype(:token))
DataPropertyRange(:p :token)
SubClassOf(:A DataSomeValuesFrom(:p xsd:integer))
)
",
        &[],
        &[],
    );
    let dropped = c.stats().dropped;
    let keys: Vec<&str> = dropped.by_kind().keys().map(String::as_str).collect();
    assert_eq!(keys, ["DataPropertyRange: unsupported data range"]);
}
