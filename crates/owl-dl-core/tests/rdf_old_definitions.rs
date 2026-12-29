//! #775: `:P owl:intersectionOf ( … )` where `:P` is an `rdfs:Class` or has no type.
//! A definition that the graph may mean otherwise must stay unread, and reported.
#![allow(clippy::unwrap_used)]
use horned_owl::model::{Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::rdf::{diagnostic, read_rdf_xml};
use std::collections::BTreeSet;

const RDFS_CLASS: &str = "<rdfs:Class rdf:about='urn:P'/>";
const OWL_CLASS: &str = "<owl:Class rdf:about='urn:P'/>";
const OR: &str = "<owl:unionOf rdf:parseType='Collection'><rdf:Description rdf:about='urn:A'/>\
     <rdf:Description rdf:about='urn:B'/></owl:unionOf>";

fn read(body: &str) -> SetOntology<RcStr> {
    let xml = format!(
        "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'
           xmlns:rdfs='http://www.w3.org/2000/01/rdf-schema#'
           xmlns:owl='http://www.w3.org/2002/07/owl#'
           xmlns:swrl='http://www.w3.org/2003/11/swrl#' xmlns:u='urn:'>
         <owl:Class rdf:about='urn:A'/><owl:Class rdf:about='urn:B'/>
         <owl:ObjectProperty rdf:about='urn:r'/><owl:DatatypeProperty rdf:about='urn:d'/>
         {body}</rdf:RDF>"
    );
    read_rdf_xml(xml.as_bytes()).unwrap()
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

const XSD_INT: &str = "http://www.w3.org/2001/XMLSchema#integer";

#[test]
fn a_name_with_another_use_is_not_made_a_class() {
    let or = about("P", OR);
    let typed = |t: &str| {
        format!(
            "<rdf:Description rdf:about='urn:P'><rdf:type rdf:resource='{t}'/></rdf:Description>"
        )
    };
    let restriction = |property: &str, rest: &str| {
        about(
            "A",
            &format!(
                "<rdfs:subClassOf><owl:Restriction><owl:onProperty rdf:resource='urn:{property}'/>\
                 {rest}</owl:Restriction></rdfs:subClassOf>"
            ),
        )
    };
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
            "equivalent data range",
            "<rdfs:Datatype rdf:about='urn:D'/>".to_owned()
                + &about("D", "<owl:equivalentClass rdf:resource='urn:P'/>"),
        ),
        // An individual.
        ("individual", typed("http://www.w3.org/2002/07/owl#NamedIndividual")),
        ("instance", typed("urn:A")),
        ("ontology", typed("http://www.w3.org/2002/07/owl#Ontology")),
        ("subject of an assertion", about("P", "<u:r rdf:resource='urn:x'/>")),
        ("object of an assertion", about("x", "<u:r rdf:resource='urn:P'/>")),
        ("same individual", about("P", "<owl:sameAs rdf:resource='urn:x'/>")),
        ("other individual", about("x", "<owl:differentFrom rdf:resource='urn:P'/>")),
        ("value", restriction("r", "<owl:hasValue rdf:resource='urn:P'/>")),
        (
            "member of an enumeration",
            format!("<owl:Class rdf:about='urn:E'><owl:oneOf>{}</owl:oneOf></owl:Class>", iris(&["urn:P"])),
        ),
        (
            "distinct individual",
            format!(
                "<owl:AllDifferent><owl:distinctMembers>{}</owl:distinctMembers></owl:AllDifferent>",
                iris(&["urn:x", "urn:P"])
            ),
        ),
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
            "rule",
            "<swrl:IndividualPropertyAtom><swrl:propertyPredicate rdf:resource='urn:P'/></swrl:IndividualPropertyAtom>".to_owned(),
        ),
    ] {
        for kind in ["", RDFS_CLASS] {
            assert_unread(what, &format!("{kind}{or}{other}"));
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
