//! #775: force the same hierarchy cutoff as the large inputs on tiny graphs.
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn check_drivers(
    body: &str,
    inconsistent: bool,
    verify: impl Fn(&owl_dl_reasoner::Classification),
) {
    let text = format!(
        "Prefix(:=<http://e/>) Ontology(
        Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))
        {body})"
    );
    let (o, _): (SetOntology<RcStr>, _) = read(
        &mut std::io::Cursor::new(text),
        ParserConfiguration::default(),
    )
    .expect("parse");
    for h in [
        owl_dl_reasoner::classify(&o).expect("classify"),
        owl_dl_reasoner::classify_n2(&o).expect("pairwise"),
    ] {
        assert_eq!(h.stats().inconsistent, inconsistent, "{body}");

        assert!(h.stats().wedge_hierarchy_blind);
        verify(&h);
    }
}

#[test]
#[allow(unsafe_code)]
fn empty_class_required_by_top_or_an_individual() {
    // SAFETY: this test is alone in its process, before any worker starts.
    unsafe {
        // Isolate the late proof from the earlier consistency checks.
        std::env::set_var("RUSTDL_CLASSIFY_INCONSISTENCY", "0");
        std::env::set_var("RUSTDL_ABOX_CHECK", "0");
        std::env::set_var("RUSTDL_CLASSIFY_CONSISTENCY_PROBE", "0");
        std::env::set_var("RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE", "1");
    }
    let chain = "EquivalentClasses(:A ObjectSomeValuesFrom(:sub :B))
        SubObjectPropertyOf(:sub :has)
        SubClassOf(:B :C)
        EquivalentClasses(:C ObjectIntersectionOf(:X ObjectSomeValuesFrom(:by :N)))
        InverseObjectProperties(:has :part)
        InverseObjectProperties(:by :inn)
        InverseObjectProperties(:other :inn)
        SubObjectPropertyOf(ObjectPropertyChain(:inn :part) :inn)
        ObjectPropertyDomain(:other :D)";
    for (proof, control) in [
        ("SubClassOf(owl:Thing :A)", "SubClassOf(:A owl:Thing)"),
        (
            "SubClassOf(owl:Thing ObjectSomeValuesFrom(:p :A))",
            "SubClassOf(owl:Thing ObjectAllValuesFrom(:p :A))",
        ),
        (
            "EquivalentClasses(owl:Thing :A)",
            "SubClassOf(owl:Thing ObjectUnionOf(:A :X))",
        ),
        (
            "SubClassOf(owl:Thing ObjectMinCardinality(1 :p :A))",
            "SubClassOf(owl:Thing ObjectMinCardinality(0 :p :A))",
        ),
        ("ClassAssertion(:A :a)", "ClassAssertion(:X :a)"),
    ] {
        let base = format!("{chain} DisjointClasses(:A :D)");
        check_drivers(&format!("{base} {control}"), false, |h| {
            assert!(h.unsatisfiable_classes().contains(&"http://e/A"));
            assert!(!h.is_subclass("http://e/D", "http://e/A"));
        });
        check_drivers(&format!("{base} {proof}"), true, |h| {
            assert!(!h.stats().consistency_undetermined);
            assert_eq!(h.unsatisfiable_classes().len(), h.classes().len());
            assert!(h.is_subclass("http://e/D", "http://e/A"));
        });
    }
}
