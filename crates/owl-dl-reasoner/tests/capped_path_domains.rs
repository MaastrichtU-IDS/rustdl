//! #775: force the same hierarchy cutoff as the large inputs on tiny graphs.
use horned_owl::io::{ParserConfiguration, ofn::reader::read};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

fn both(body: &str, verify: impl Fn(&owl_dl_reasoner::Classification)) {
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
        assert!(!h.stats().inconsistent);

        assert!(h.stats().wedge_hierarchy_blind);
        verify(&h);
    }
}

fn check(body: &str, expected: bool) {
    both(body, |h| {
        assert!(h.unsatisfiable_classes().is_empty());
        assert_eq!(
            h.is_subclass("http://e/A", "http://e/D"),
            expected,
            "{body}"
        );
    });
}

#[test]
#[allow(unsafe_code)]
fn signed_domain_and_binary_chain_require_every_premise() {
    // SAFETY: this test is alone in its process, before any worker starts.
    unsafe {
        std::env::set_var("RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE", "1");
        std::env::set_var(
            "RUSTDL_CLASSIFY_TEST_CUT_PAIRS",
            "http://e/A http://e/D;http://e/D http://e/A",
        );
    }
    let single = "SubClassOf(:A ObjectSomeValuesFrom(:r :B))
        InverseObjectProperties(:r :s)
        SubObjectPropertyOf(:s :t) SubObjectPropertyOf(:t :u)
        ObjectPropertyRange(:u :D)";
    check(single, true);
    check(
        &single.replace("ObjectPropertyRange", "ObjectPropertyDomain"),
        false,
    );
    check(&single.replace("SubObjectPropertyOf(:t :u)", ""), false);
    let chain = "EquivalentClasses(:A ObjectSomeValuesFrom(:sub :B))
        SubObjectPropertyOf(:sub :has)
        SubClassOf(:B :C)
        EquivalentClasses(:C ObjectIntersectionOf(:X ObjectSomeValuesFrom(:by :N)))
        InverseObjectProperties(:has :part)
        InverseObjectProperties(:by :inn)
        InverseObjectProperties(:other :inn)
        SubObjectPropertyOf(ObjectPropertyChain(:inn :part) :inn)
        ObjectPropertyDomain(:other :D)";
    check(chain, true);
    check(&chain.replace("SubClassOf(:B :C)", ""), false);
    check(&chain.replace(":inn :part", ":part :inn"), false);
    check(
        &chain.replace("ObjectIntersectionOf", "ObjectUnionOf"),
        false,
    );
    check(
        &chain.replace("ObjectSomeValuesFrom(:by", "ObjectAllValuesFrom(:by"),
        false,
    );

    both(single, |h| {
        assert!(h.stats().timed_out_pairs > 0);
        assert!(h.is_subclass("http://e/A", "http://e/D"));
    });
    both(
        &format!(
            "{single} EquivalentClasses(:A ObjectOneOf(:a)) EquivalentClasses(:D ObjectOneOf(:d))"
        ),
        |h| {
            assert!(h.is_subclass("http://e/D", "http://e/A"));
        },
    );
    for contradiction in [
        "SubClassOf(:A owl:Nothing)",
        "SubClassOf(:B owl:Nothing)",
        "SubClassOf(:D owl:Nothing)",
        "DisjointClasses(:A :D)",
        "SubClassOf(:A :X) SubClassOf(:D :Y) DisjointClasses(:X :Y)",
    ] {
        both(
            &format!("{single} {contradiction} SubClassOf(:Child :A)"),
            |h| {
                let empty = h.unsatisfiable_classes();
                assert!(empty.contains(&"http://e/A"), "{contradiction}");
                assert!(empty.contains(&"http://e/Child"), "{contradiction}");
            },
        );
    }
    // A longer chain cannot use just its first two legs.
    check(&chain.replace(":inn :part", ":third :inn :part"), false);
}
