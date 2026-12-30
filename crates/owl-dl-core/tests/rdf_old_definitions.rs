//! #775: `:P owl:intersectionOf ( … )` where `:P` is an `rdfs:Class` or has no type.
//! A definition that the graph may mean otherwise must stay unread, and reported.
#![allow(clippy::unwrap_used)]
use horned_owl::error::HornedError;
use horned_owl::model::{Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::rdf::{diagnostic, read_rdf_xml};
use std::collections::BTreeSet;

const RDFS_CLASS: &str = "<rdfs:Class rdf:about='urn:P'/>";
const OWL_CLASS: &str = "<owl:Class rdf:about='urn:P'/>";
const OR: &str = "<owl:unionOf rdf:parseType='Collection'><rdf:Description rdf:about='urn:A'/>\
     <rdf:Description rdf:about='urn:B'/></owl:unionOf>";

fn read(body: &str) -> SetOntology<RcStr> {
    try_read(body).unwrap()
}

fn try_read(body: &str) -> Result<SetOntology<RcStr>, HornedError> {
    let xml = format!(
        "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'
           xmlns:rdfs='http://www.w3.org/2000/01/rdf-schema#'
           xmlns:owl='http://www.w3.org/2002/07/owl#'
           xmlns:swrl='http://www.w3.org/2003/11/swrl#' xmlns:u='urn:'>
         <owl:Class rdf:about='urn:A'/><owl:Class rdf:about='urn:B'/>
         <owl:ObjectProperty rdf:about='urn:r'/><owl:DatatypeProperty rdf:about='urn:d'/>
         {body}</rdf:RDF>"
    );
    read_rdf_xml(xml.as_bytes())
}

fn about(name: &str, content: &str) -> String {
    format!("<rdf:Description rdf:about='urn:{name}'>{content}</rdf:Description>")
}

fn axioms(o: &SetOntology<RcStr>) -> BTreeSet<String> {
    o.iter()
        .filter(|a| diagnostic(&a.component).is_none())
        .map(|a| format!("{a:?}"))
        .collect()
}

fn dropped(o: &SetOntology<RcStr>) -> u32 {
    o.iter()
        .filter_map(|a| diagnostic(&a.component))
        .map(|(_, n)| n)
        .sum()
}

/// `:P` did not become a class: neither a declaration nor a definition.
fn assert_unread(what: &str, body: &str) {
    let o = read(body);
    for a in &o {
        let class = matches!(&a.component, Component::DeclareClass(c) if c.0.0.as_ref() == "urn:P");
        let definition = matches!(&a.component, Component::EquivalentClasses(e)
            if format!("{e:?}").contains("Class(Class(IRI(\"urn:P\")))"));
        assert!(!class && !definition, "{what}: {a:?}");
    }
    assert!(dropped(&o) > 0, "{what}: nothing reported");
}

fn list(members: &[&str]) -> String {
    members
        .iter()
        .rev()
        .fold("<rdf:Description rdf:about='http://www.w3.org/1999/02/22-rdf-syntax-ns#nil'/>".to_owned(), |tail, m| {
            format!("<rdf:Description><rdf:first {m}</rdf:first><rdf:rest>{tail}</rdf:rest></rdf:Description>")
        })
}

fn iris(names: &[&str]) -> String {
    let members: Vec<_> = names
        .iter()
        .map(|n| format!("><rdf:Description rdf:about='{n}'/>"))
        .collect();
    list(&members.iter().map(String::as_str).collect::<Vec<_>>())
}

fn typed(class: &str) -> String {
    about("P", &format!("<rdf:type rdf:resource='{class}'/>"))
}

fn restriction(property: &str, rest: &str) -> String {
    about(
        "A",
        &format!(
            "<rdfs:subClassOf><owl:Restriction><owl:onProperty rdf:resource='urn:{property}'/>\
             {rest}</owl:Restriction></rdfs:subClassOf>"
        ),
    )
}

const XSD_INT: &str = "http://www.w3.org/2001/XMLSchema#integer";

#[test]
fn a_name_with_another_use_is_not_made_a_class() {
    let or = about("P", OR);
    let some = "<owl:someValuesFrom rdf:resource='urn:P'/>";
    for (what, other) in [
        // A data range.
        ("datatype", typed("http://www.w3.org/2000/01/rdf-schema#Datatype")),
        ("range", about("d", "<rdfs:range rdf:resource='urn:P'/>")),
        (
            "range of a property with literal values",
            about("e", "<rdfs:range rdf:resource='urn:P'/>") + &about("x", "<u:e>1</u:e>"),
        ),
        ("filler", restriction("d", some)),
        (
            "qualified filler",
            restriction("d", "<owl:onDataRange rdf:resource='urn:P'/>"),
        ),
        (
            "literal",
            about("x", "<rdfs:comment rdf:datatype='urn:P'>1</rdfs:comment>"),
        ),
        (
            "below a datatype",
            about("P", &format!("<rdfs:subClassOf rdf:resource='{XSD_INT}'/>")),
        ),
        (
            "below a name for a datatype",
            about("P", "<rdfs:subClassOf rdf:resource='urn:D'/>") + "<rdfs:Datatype rdf:about='urn:D'/>",
        ),
        (
            "equivalent to a built-in datatype",
            format!("<rdf:Description rdf:about='{XSD_INT}'><owl:equivalentClass rdf:resource='urn:P'/></rdf:Description>"),
        ),
        (
            "equivalent data range",
            "<rdfs:Datatype rdf:about='urn:D'/>".to_owned()
                + &about("D", "<owl:equivalentClass rdf:resource='urn:P'/>"),
        ),
        // What is said about the ontology is read as an annotation.
        ("ontology", typed("http://www.w3.org/2002/07/owl#Ontology")),
        // A property.
        ("property", typed("http://www.w3.org/2002/07/owl#ObjectProperty")),
        ("RDF property", typed("http://www.w3.org/1999/02/22-rdf-syntax-ns#Property")),
        ("predicate", about("x", "<u:P rdf:resource='urn:y'/>")),
        ("subproperty", about("P", "<rdfs:subPropertyOf rdf:resource='urn:r'/>")),
        ("superproperty", about("r", "<rdfs:subPropertyOf rdf:resource='urn:P'/>")),
        ("inverse", about("r", "<owl:inverseOf rdf:resource='urn:P'/>")),
        ("domain", about("P", "<rdfs:domain rdf:resource='urn:A'/>")),
        ("restricted property", restriction("P", "<owl:someValuesFrom rdf:resource='urn:A'/>")),
        (
            "disjoint properties",
            format!(
                "<owl:AllDisjointProperties><owl:members>{}</owl:members></owl:AllDisjointProperties>",
                iris(&["urn:r", "urn:P"])
            ),
        ),
        (
            "rule",
            "<swrl:IndividualPropertyAtom><swrl:propertyPredicate rdf:resource='urn:P'/></swrl:IndividualPropertyAtom>".to_owned(),
        ),
    ] {
        for kind in ["", RDFS_CLASS] {
            assert_unread(what, &format!("{kind}{or}{other}"));
        }
    }
}

/// OWL 2 allows a name to be a class and an individual. Being an individual is a reason
/// against a class only where nothing says that the name is one.
#[test]
fn an_individual_is_a_class_only_if_typed_as_one() {
    let or = about("P", OR);
    let equivalent = about("P", "<owl:equivalentClass rdf:resource='urn:A'/>");
    for (what, other) in [
        (
            "individual",
            typed("http://www.w3.org/2002/07/owl#NamedIndividual"),
        ),
        ("instance", typed("urn:A")),
        (
            "subject of an assertion",
            about("P", "<u:r rdf:resource='urn:x'/>"),
        ),
        (
            "object of an assertion",
            about("x", "<u:r rdf:resource='urn:P'/>"),
        ),
        (
            "same individual",
            about("P", "<owl:sameAs rdf:resource='urn:x'/>"),
        ),
        (
            "other individual",
            about("x", "<owl:differentFrom rdf:resource='urn:P'/>"),
        ),
        (
            "value",
            restriction("r", "<owl:hasValue rdf:resource='urn:P'/>"),
        ),
        (
            "member of an enumeration",
            format!(
                "<owl:Class rdf:about='urn:E'><owl:oneOf>{}</owl:oneOf></owl:Class>",
                iris(&["urn:P"])
            ),
        ),
        (
            "distinct individual",
            format!(
                "<owl:AllDifferent><owl:distinctMembers>{}</owl:distinctMembers></owl:AllDifferent>",
                iris(&["urn:x", "urn:P"])
            ),
        ),
        (
            "distinct member",
            format!(
                "<owl:AllDifferent><owl:members>{}</owl:members></owl:AllDifferent>",
                iris(&["urn:x", "urn:P"])
            ),
        ),
    ] {
        for definition in [&or, &equivalent] {
            assert_unread(what, &format!("{definition}{other}"));
            let o = read(&format!("{RDFS_CLASS}{definition}{other}"));
            let declared = read(&format!("{OWL_CLASS}{definition}{other}"));
            assert_eq!(axioms(&o), axioms(&declared), "{what}");
            assert_eq!(dropped(&o), dropped(&declared), "{what}");
        }
    }
}

/// horned-owl refuses a file with such an axiom unless the name is declared. Now only the
/// axiom is left out.
#[test]
fn an_equivalence_that_cannot_be_read_does_not_cost_the_file() {
    let datatype = "<rdfs:Datatype rdf:about='urn:D'/>";
    let resource = |iri: &str| format!("<owl:equivalentClass rdf:resource='{iri}'/>");
    let nested = |content: &str| format!("<owl:equivalentClass>{content}</owl:equivalentClass>");
    let to_a = resource("urn:A");
    for (what, object, other) in [
        ("built-in datatype", resource(XSD_INT), ""),
        (
            "rdfs:Literal",
            resource("http://www.w3.org/2000/01/rdf-schema#Literal"),
            "",
        ),
        ("declared datatype", resource("urn:D"), datatype),
        ("data range", nested("<rdfs:Datatype/>"), ""),
        ("untyped expression", nested("<rdf:Description/>"), ""),
        ("literal", nested("1"), ""),
        (
            "range",
            to_a.clone(),
            "<rdf:Description rdf:about='urn:d'><rdfs:range rdf:resource='urn:P'/></rdf:Description>",
        ),
        (
            "property",
            to_a.clone(),
            "<owl:ObjectProperty rdf:about='urn:P'/>",
        ),
        (
            "OWL 1 data range",
            to_a.clone(),
            "<owl:DataRange rdf:about='urn:P'/>",
        ),
        (
            "equivalent to a name for a datatype",
            resource("urn:Q"),
            "<rdf:Description rdf:about='urn:d'><rdfs:range rdf:resource='urn:Q'/></rdf:Description>",
        ),
        // One that can be read does not make up for one that cannot.
        ("two", format!("{to_a}{}", resource(XSD_INT)), ""),
    ] {
        for kind in ["", RDFS_CLASS] {
            let body = format!("{kind}{}{other}", about("P", &object));
            assert_unread(what, &body);
            let kept = about("A", "<rdfs:subClassOf rdf:resource='urn:B'/>");
            assert!(format!("{:?}", read(&format!("{body}{kept}"))).contains("SubClassOf"));
        }
    }
    // Two names without types: nothing says whether these are classes or datatypes.
    let untyped = about("P", &resource("urn:Q"));
    assert_unread("untyped", &untyped);
    assert_unread(
        "untyped chain",
        &format!("{untyped}{}", about("Q", &resource("urn:R"))),
    );
    // As for a class, both are counted.
    let one = dropped(&read(&about("P", &resource(XSD_INT))));
    let two = about("P", &resource(XSD_INT)) + &about("Q", &resource(XSD_INT));
    assert_eq!((one, dropped(&read(&two))), (1, 2));
}

#[test]
fn other_errors_stay_errors() {
    let equivalent = about("P", "<owl:equivalentClass rdf:resource='urn:A'/>");
    let annotation = "<owl:AnnotationProperty rdf:about='urn:n'/>".to_owned()
        + &restriction("n", "<owl:someValuesFrom rdf:resource='urn:A'/>");
    for body in [
        annotation.clone(),
        format!("{equivalent}{annotation}"),
        format!("{equivalent}<owl:Class>"),
        format!("{equivalent}<owl:Class rdf:about='urn:a b'/>"),
    ] {
        assert!(try_read(&body).is_err(), "{body}");
    }
}

#[test]
fn an_unambiguous_equivalence_reads_as_for_a_declared_class() {
    let resource = |iri: &str| format!("<owl:equivalentClass rdf:resource='{iri}'/>");
    let nested = |content: &str| format!("<owl:equivalentClass>{content}</owl:equivalentClass>");
    for (what, content) in [
        ("class", resource("urn:A")),
        ("owl:Thing", resource("http://www.w3.org/2002/07/owl#Thing")),
        (
            "expression",
            nested(&format!("<owl:Class>{OR}</owl:Class>")),
        ),
        ("and a definition", format!("{}{OR}", resource("urn:B"))),
        ("two", format!("{}{}", resource("urn:A"), resource("urn:B"))),
    ] {
        let body = about("P", &content);
        let declared = read(&format!("{OWL_CLASS}{body}"));
        assert_eq!(dropped(&declared), 0, "{what}");
        assert!(
            format!("{declared:?}").contains("EquivalentClasses"),
            "{what}"
        );
        for kind in ["", RDFS_CLASS] {
            let o = read(&format!("{kind}{body}"));
            assert_eq!(axioms(&o), axioms(&declared), "{what} {kind}");
            assert_eq!(dropped(&o), 0, "{what} {kind}");
        }
    }
}

/// One name that is known to be a class makes the others classes.
#[test]
fn an_equivalence_carries_the_class_over() {
    let equivalent =
        |a: &str, b: &str| about(a, &format!("<owl:equivalentClass rdf:resource='urn:{b}'/>"));
    let pq = equivalent("P", "Q");
    for (what, body, count) in [
        ("type of the subject", format!("{RDFS_CLASS}{pq}"), 0),
        // The type of `Q` itself is not mapped.
        (
            "type of the object",
            format!("{pq}<rdfs:Class rdf:about='urn:Q'/>"),
            1,
        ),
        (
            "definition of the object",
            format!("{pq}{}", about("Q", OR)),
            0,
        ),
        ("chain", format!("{pq}{}", equivalent("Q", "A")), 0),
        (
            "other direction",
            format!("{pq}{}", equivalent("A", "Q")),
            0,
        ),
    ] {
        let o = read(&body);
        let text = format!("{o:?}");
        assert!(
            text.contains("DeclareClass(Class(IRI(\"urn:P\")))"),
            "{what}"
        );
        assert!(
            text.contains("[Class(Class(IRI(\"urn:P\"))), Class(Class(IRI(\"urn:Q\")))]"),
            "{what}: {text}"
        );
        assert_eq!(dropped(&o), count, "{what}");
    }
}

/// The first error is repaired, so the message must be about the second.
#[test]
fn an_error_after_the_repair_is_the_one_reported() {
    let equivalent = about("P", "<owl:equivalentClass rdf:resource='urn:A'/>");
    let undeclared = about("p1", "<owl:equivalentProperty rdf:resource='urn:p2'/>");
    let error = |body: &str| try_read(body).unwrap_err().to_string();
    for body in [
        format!("{equivalent}{undeclared}"),
        format!("{undeclared}{equivalent}"),
    ] {
        let message = error(&body);
        assert!(
            message.contains("urn:p1") && !message.contains("urn:P"),
            "{message}"
        );
    }
    assert!(error(&undeclared).contains("urn:p1"));
}

#[test]
fn two_names_can_share_a_list() {
    let list = format!(
        "<rdf:Description rdf:nodeID='l'><rdf:first rdf:resource='urn:A'/><rdf:rest>{}</rdf:rest>\
         </rdf:Description>",
        iris(&["urn:B"])
    );
    let body = about("P", "<owl:unionOf rdf:nodeID='l'/>")
        + &about("Q", "<owl:unionOf rdf:nodeID='l'/>")
        + &list;
    let declared = read(&format!("{OWL_CLASS}<owl:Class rdf:about='urn:Q'/>{body}"));
    let o = read(&body);
    assert_eq!(axioms(&o), axioms(&declared));
    assert_eq!((dropped(&o), dropped(&declared)), (0, 0));
    let definitions = o
        .iter()
        .filter(|a| matches!(a.component, Component::EquivalentClasses(_)));
    assert_eq!(definitions.count(), 2);
}

/// A long list with too many users to be copied for all is reported. A short one still is read.
#[test]
fn a_long_shared_list_does_not_cost_a_short_one() {
    use std::fmt::Write as _;
    let nil = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
    let mut body = String::new();
    for i in 0..12 {
        write!(
            body,
            "<owl:Class rdf:about='urn:P{i}'><owl:unionOf rdf:nodeID='l0'/></owl:Class>"
        )
        .unwrap();
    }
    for i in 0..2 {
        write!(
            body,
            "<owl:Class rdf:about='urn:Q{i}'><owl:unionOf rdf:nodeID='s0'/></owl:Class>"
        )
        .unwrap();
    }
    for (name, n) in [("l", 400), ("s", 2)] {
        for i in 0..n {
            let rest = if i + 1 < n {
                format!("rdf:nodeID='{name}{}'", i + 1)
            } else {
                format!("rdf:resource='{nil}'")
            };
            write!(
                body,
                "<rdf:Description rdf:nodeID='{name}{i}'><rdf:first rdf:resource='urn:A'/>\
                 <rdf:rest {rest}/></rdf:Description>"
            )
            .unwrap();
        }
    }
    let o = read(&body);
    let of = |name: &str| {
        o.iter()
            .filter(|a| matches!(a.component, Component::EquivalentClasses(_)))
            .filter(|a| format!("{a:?}").contains(&format!("IRI(\"urn:{name}")))
            .count()
    };
    assert_eq!(of("Q"), 2);
    assert!(of("P") < 12 && dropped(&o) > 0);
}

#[test]
fn the_order_of_type_and_definition_does_not_matter() {
    let individual = typed("http://www.w3.org/2002/07/owl#NamedIndividual");
    for definition in [
        about("P", OR),
        about("P", "<owl:equivalentClass rdf:resource='urn:A'/>"),
    ] {
        // As an individual, `:P` depends on the type.
        let before = read(&format!("{RDFS_CLASS}{definition}{individual}"));
        for body in [
            format!("{definition}{RDFS_CLASS}{individual}"),
            format!("{individual}{definition}{RDFS_CLASS}"),
        ] {
            let after = read(&body);
            assert_eq!(axioms(&after), axioms(&before));
            assert_eq!(dropped(&after), 0);
        }
        let datatype = typed("http://www.w3.org/2000/01/rdf-schema#Datatype");
        let after = read(&format!("{definition}{datatype}"));
        let before = read(&format!("{datatype}{definition}"));
        assert_eq!(axioms(&after), axioms(&before));
        assert_eq!(dropped(&after), dropped(&before));
        assert!(!format!("{after:?}").contains("Class(Class(IRI(\"urn:P\")))"));
    }
}

#[test]
fn annotations_stay_with_the_axiom() {
    let annotated = |property: &str, target: &str| {
        format!(
            "<owl:Axiom><owl:annotatedSource rdf:resource='urn:P'/><owl:annotatedProperty \
             rdf:resource='http://www.w3.org/2002/07/owl#{property}'/><owl:annotatedTarget {target}/>\
             <rdfs:comment>note</rdfs:comment></owl:Axiom>"
        )
    };
    let list = "<rdf:Description rdf:nodeID='l'><rdf:first rdf:resource='urn:A'/><rdf:rest \
         rdf:resource='http://www.w3.org/1999/02/22-rdf-syntax-ns#nil'/></rdf:Description>";
    for body in [
        about("P", "<owl:unionOf rdf:nodeID='l'/>")
            + list
            + &annotated("unionOf", "rdf:nodeID='l'"),
        about("P", "<owl:equivalentClass rdf:resource='urn:A'/>")
            + &annotated("equivalentClass", "rdf:resource='urn:A'"),
    ] {
        let declared = read(&format!("{OWL_CLASS}{body}"));
        for kind in ["", RDFS_CLASS] {
            let o = read(&format!("{kind}{body}"));
            assert_eq!(axioms(&o), axioms(&declared), "{kind}{body}");
            assert_eq!(dropped(&o), 0, "{kind}{body}");
            assert!(
                o.iter()
                    .any(|a| matches!(a.component, Component::EquivalentClasses(_))
                        && a.ann.len() == 1),
                "{o:?}"
            );
        }
    }
    // Left out with its annotation, and both are counted.
    let untyped = about("P", "<owl:equivalentClass rdf:resource='urn:Q'/>");
    let note = annotated("equivalentClass", "rdf:resource='urn:Q'");
    assert_unread("annotated", &format!("{untyped}{note}"));
    assert!(dropped(&read(&format!("{untyped}{note}"))) > dropped(&read(&untyped)));
}

#[test]
fn a_deprecated_class_is_a_class() {
    let deprecated = typed("http://www.w3.org/2002/07/owl#DeprecatedClass");
    // With an untyped name, only the type can say so. And it outweighs use as an individual.
    let equivalent = about("P", "<owl:equivalentClass rdf:resource='urn:Q'/>");
    let individual = about("P", "<u:r rdf:resource='urn:x'/>");
    for body in [equivalent, about("P", OR)] {
        let o = read(&format!("{deprecated}{body}{individual}"));
        let declared = read(&format!("{OWL_CLASS}{deprecated}{body}{individual}"));
        assert_eq!(axioms(&o), axioms(&declared));
        assert_eq!(dropped(&o), dropped(&declared));
        assert!(format!("{o:?}").contains("EquivalentClasses"));
    }
}

/// OWL 2 allows a name to be a class and a property. These two uses do not count against a class.
#[test]
fn a_key_or_a_restriction_on_several_properties_is_no_objection() {
    let or = about("P", OR);
    let members = iris(&["urn:P"]);
    for other in [
        about("A", &format!("<owl:hasKey>{members}</owl:hasKey>")),
        about(
            "A",
            &format!(
                "<rdfs:subClassOf><owl:Restriction><owl:onProperties>{members}</owl:onProperties>\
                 <owl:someValuesFrom rdf:resource='{XSD_INT}'/></owl:Restriction></rdfs:subClassOf>"
            ),
        ),
    ] {
        let o = read(&format!("{or}{other}"));
        let declared = read(&format!("{OWL_CLASS}{or}{other}"));
        assert_eq!(axioms(&o), axioms(&declared));
        assert_eq!(dropped(&o), dropped(&declared));
        assert!(format!("{o:?}").contains("EquivalentClasses"));
    }
    // The values of such a restriction are literals, so `:P` is a datatype here.
    let values = format!(
        "<rdfs:subClassOf><owl:Restriction><owl:onProperties>{}</owl:onProperties>\
         <owl:someValuesFrom rdf:resource='urn:P'/></owl:Restriction></rdfs:subClassOf>",
        iris(&["urn:d"])
    );
    assert_unread(
        "values",
        &format!("{RDFS_CLASS}{or}{}", about("A", &values)),
    );
}

/// What is said about an ontology is not a definition of a class, also if there are two.
#[test]
fn ontology_headers_do_not_become_classes() {
    let header = |name: &str| format!("<owl:Ontology rdf:about='urn:{name}'/>");
    let or = about("P", OR);
    for headers in [
        header("P"),
        header("P") + &header("o"),
        header("o") + &header("P"),
    ] {
        for kind in ["", RDFS_CLASS] {
            let o = read(&format!("{headers}{kind}{or}"));
            assert!(!format!("{o:?}").contains("DeclareClass(Class(IRI(\"urn:P\")))"));
            assert!(dropped(&o) > 0);
        }
    }
    // Two other headers do not keep a definition from being read.
    let headers = header("o") + &header("o2");
    let o = read(&format!("{headers}{or}"));
    assert_eq!(
        axioms(&o),
        axioms(&read(&format!("{headers}{OWL_CLASS}{or}")))
    );
    assert!(format!("{o:?}").contains("EquivalentClasses"));
}

/// The reader needs no declaration for these. Only the type itself is reported.
#[test]
fn other_axioms_about_an_undeclared_class_are_read() {
    let to = |s: &str, p: &str| about(s, &format!("<{p} rdf:resource='urn:P'/>"));
    let from = |p: &str| about("P", &format!("<{p} rdf:resource='urn:A'/>"));
    for (what, body, axiom) in [
        ("subclass", from("rdfs:subClassOf"), "SubClassOf"),
        ("superclass", to("A", "rdfs:subClassOf"), "SubClassOf"),
        ("disjoint", from("owl:disjointWith"), "DisjointClasses"),
        (
            "disjoint object",
            to("A", "owl:disjointWith"),
            "DisjointClasses",
        ),
        (
            "equivalent object",
            to("A", "owl:equivalentClass"),
            "EquivalentClasses",
        ),
        ("domain", to("r", "rdfs:domain"), "ObjectPropertyDomain"),
        ("range", to("r", "rdfs:range"), "ObjectPropertyRange"),
        (
            "disjoint union",
            about(
                "P",
                &format!(
                    "<owl:disjointUnionOf>{}</owl:disjointUnionOf>",
                    iris(&["urn:A", "urn:B"])
                ),
            ),
            "DisjointUnion",
        ),
        (
            "filler",
            restriction("r", "<owl:someValuesFrom rdf:resource='urn:P'/>"),
            "ObjectSomeValuesFrom",
        ),
        (
            "qualified filler",
            restriction(
                "r",
                "<owl:onClass rdf:resource='urn:P'/><owl:maxQualifiedCardinality rdf:datatype=\
                     'http://www.w3.org/2001/XMLSchema#nonNegativeInteger'>1</owl:maxQualifiedCardinality>",
            ),
            "ObjectMaxCardinality",
        ),
    ] {
        for (kind, count) in [("", 0), (RDFS_CLASS, 1)] {
            let o = read(&format!("{kind}{body}"));
            assert!(format!("{o:?}").contains(axiom), "{what} {kind}: {o:?}");
            assert_eq!(dropped(&o), count, "{what} {kind}");
        }
    }
}

#[test]
fn an_operand_that_cannot_be_read_leaves_the_definition_out() {
    let nested = "<rdf:Description>\
         <rdf:type rdf:resource='http://www.w3.org/2000/01/rdf-schema#Class'/></rdf:Description>";
    let resource = |iri: &str| format!("><rdf:Description rdf:about='{iri}'/>");
    let a = resource("urn:A");
    for (what, member) in [
        ("literal", ">1".to_owned()),
        ("built-in datatype", resource(XSD_INT)),
        (
            "rdfs:Literal",
            resource("http://www.w3.org/2000/01/rdf-schema#Literal"),
        ),
        (
            "rdfs:Resource",
            resource("http://www.w3.org/2000/01/rdf-schema#Resource"),
        ),
        ("declared datatype", resource("urn:D")),
        ("enumerated literals", resource("urn:L")),
        ("untyped class expression", format!(">{nested}")),
        ("data range", "><rdfs:Datatype/>".to_owned()),
    ] {
        let extra = "<rdfs:Datatype rdf:about='urn:D'/>".to_owned()
            + &about("L", &format!("<owl:oneOf>{}</owl:oneOf>", list(&[">1"])));
        for (kind, op) in [
            ("", "unionOf"),
            (RDFS_CLASS, "unionOf"),
            (RDFS_CLASS, "intersectionOf"),
        ] {
            let body = about(
                "P",
                &format!("<owl:{op}>{}</owl:{op}>", list(&[&a, &member])),
            );
            assert_unread(what, &format!("{kind}{extra}{body}"));
        }
    }
    for (what, object) in [
        ("literal complement", ">1</owl:complementOf>".to_owned()),
        (
            "datatype complement",
            format!(" rdf:resource='{XSD_INT}'/>"),
        ),
        (
            "untyped complement",
            format!(">{nested}</owl:complementOf>"),
        ),
    ] {
        let body = about("P", &format!("<owl:complementOf{object}"));
        assert_unread(what, &format!("{RDFS_CLASS}{body}"));
    }
    // Not only literals: one is enough.
    for members in [
        vec![">1", ">2"],
        vec!["><rdf:Description rdf:about='urn:x'/>", ">2"],
        vec!["><owl:Class/>"],
    ] {
        let body = about("P", &format!("<owl:oneOf>{}</owl:oneOf>", list(&members)));
        assert_unread("enumeration", &format!("{RDFS_CLASS}{body}"));
        assert_unread("enumeration", &body);
    }
}

#[test]
fn a_malformed_list_is_not_read() {
    let first = "<rdf:first rdf:resource='urn:A'/>";
    let nil = "<rdf:rest rdf:resource='http://www.w3.org/1999/02/22-rdf-syntax-ns#nil'/>";
    for (what, cell) in [
        ("no end", first.to_owned()),
        ("no member", nil.to_owned()),
        ("cycle", format!("{first}<rdf:rest rdf:nodeID='l'/>")),
        (
            "two members in a cell",
            format!("{first}<rdf:first rdf:resource='urn:B'/>{nil}"),
        ),
        (
            "named rest",
            format!("{first}<rdf:rest rdf:resource='urn:l'/>"),
        ),
    ] {
        let list = format!("<rdf:Description rdf:nodeID='l'>{cell}</rdf:Description>");
        for op in ["intersectionOf", "unionOf", "oneOf"] {
            let body = about("P", &format!("<owl:{op} rdf:nodeID='l'/>"));
            assert_unread(what, &format!("{RDFS_CLASS}{body}{list}"));
            // One that can be read does not make up for one that cannot.
            assert_unread(what, &format!("{RDFS_CLASS}{body}{list}{}", about("P", OR)));
        }
    }
    // It costs only its own definition.
    let bad = "<rdf:Description rdf:nodeID='l'><rdf:first rdf:resource='urn:A'/></rdf:Description>";
    let bad = about("P", "<owl:unionOf rdf:nodeID='l'/>") + bad;
    let o = format!("{:?}", read(&format!("{bad}{}", about("Q", OR))));
    assert!(o.contains("DeclareClass(Class(IRI(\"urn:Q\")))"), "{o}");
    assert!(!o.contains("DeclareClass(Class(IRI(\"urn:P\")))"), "{o}");
    let nil = "http://www.w3.org/1999/02/22-rdf-syntax-ns#nil";
    for op in ["intersectionOf", "unionOf", "oneOf"] {
        for object in [nil, "urn:l"] {
            let body = about("P", &format!("<owl:{op} rdf:resource='{object}'/>"));
            assert_unread("no blank node", &format!("{RDFS_CLASS}{body}"));
        }
    }
}

#[test]
fn an_unambiguous_definition_reads_as_for_a_declared_class() {
    let collection = |op: &str, members: &str| {
        about(
            "P",
            &format!("<owl:{op} rdf:parseType='Collection'>{members}</owl:{op}>"),
        )
    };
    let ab = "<rdf:Description rdf:about='urn:A'/><rdf:Description rdf:about='urn:B'/>";
    let restriction = "<owl:Restriction><owl:onProperty rdf:resource='urn:r'/>\
         <owl:someValuesFrom rdf:resource='urn:B'/></owl:Restriction>";
    let or = about("P", OR);
    for (what, body) in [
        ("intersection", collection("intersectionOf", ab)),
        ("union", or.clone()),
        ("enumeration", collection("oneOf", ab)),
        (
            "complement",
            about("P", "<owl:complementOf rdf:resource='urn:A'/>"),
        ),
        (
            "restriction",
            collection("intersectionOf", &format!("{ab}{restriction}")),
        ),
        (
            "nested",
            collection("intersectionOf", &format!("<owl:Class>{OR}</owl:Class>")),
        ),
        (
            "owl:Thing",
            collection(
                "unionOf",
                "<rdf:Description rdf:about='http://www.w3.org/2002/07/owl#Thing'/>",
            ),
        ),
        (
            "untyped operands",
            collection("unionOf", "<rdf:Description rdf:about='urn:x'/>"),
        ),
        (
            "two definitions",
            format!("{or}{}", collection("intersectionOf", ab)),
        ),
        // Uses that agree with a class.
        (
            "range",
            format!("{or}{}", about("r", "<rdfs:range rdf:resource='urn:P'/>")),
        ),
        (
            "below",
            format!(
                "{or}{}",
                about("P", "<rdfs:subClassOf rdf:resource='urn:A'/>")
            ),
        ),
        (
            "equivalent",
            format!(
                "{or}{}",
                about("A", "<owl:equivalentClass rdf:resource='urn:P'/>")
            ),
        ),
        (
            "instance",
            format!("{or}{}", about("x", "<rdf:type rdf:resource='urn:P'/>")),
        ),
        (
            "note",
            format!(
                "{or}{}",
                about("P", "<u:note>text</u:note><rdfs:label>P</rdfs:label>")
            ),
        ),
        (
            "disjoint",
            format!(
                "{or}<owl:AllDisjointClasses><owl:members>{}</owl:members></owl:AllDisjointClasses>",
                iris(&["urn:P", "urn:C"])
            ),
        ),
        (
            "literal values elsewhere",
            format!(
                "{or}{}",
                about("d", &format!("<rdfs:range rdf:resource='{XSD_INT}'/>"))
            ),
        ),
        // A declared class next to a datatype stays one, and so does what it defines.
        (
            "operand below a datatype",
            format!(
                "{or}{}",
                about("A", &format!("<rdfs:subClassOf rdf:resource='{XSD_INT}'/>"))
            ),
        ),
    ] {
        let declared = read(&format!("{OWL_CLASS}{body}"));
        assert_eq!(dropped(&declared), 0, "{what}");
        assert!(
            format!("{declared:?}").contains("EquivalentClasses"),
            "{what}"
        );
        for kind in ["", RDFS_CLASS] {
            let o = read(&format!("{kind}{body}"));
            assert_eq!(axioms(&o), axioms(&declared), "{what} {kind}");
            assert_eq!(dropped(&o), 0, "{what} {kind}");
        }
    }
}

/// Other content that the reader cannot map stays reported.
#[test]
fn only_what_is_read_leaves_the_report() {
    let rest = "<rdfs:Class rdf:about='urn:Q'/>";
    let o = read(&format!("{RDFS_CLASS}{}{rest}", about("P", OR)));
    assert_eq!(dropped(&o), dropped(&read(rest)));
    assert_eq!(dropped(&o), 1);
}
