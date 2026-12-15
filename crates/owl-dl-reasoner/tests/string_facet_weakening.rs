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

/// D10: the reproducer's answer comes from weakened axioms, so it must not be certified
/// complete, and `dropped` names the approximation (not "unsupported data range").
#[test]
fn reporter_reproducer_signals_the_approximation() {
    let c = check(REPRO, &["Person"], &[]);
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
