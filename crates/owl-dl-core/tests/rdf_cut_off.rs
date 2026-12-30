//! A file cut off between two elements must be an error, not a smaller ontology (#775).
#![allow(clippy::unwrap_used)]
use owl_dl_core::rdf::read_rdf_xml;

const START: &str = "<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'
    xmlns:rdfs='http://www.w3.org/2000/01/rdf-schema#' xmlns:owl='http://www.w3.org/2002/07/owl#'>";
const CLASS: &str = "<owl:Class rdf:about='urn:A'>\
    <rdfs:subClassOf rdf:resource='urn:B'/><rdfs:label>a</rdfs:label></owl:Class>";

fn classes(xml: &str) -> usize {
    let o = read_rdf_xml(xml.as_bytes()).unwrap_or_else(|e| panic!("{xml}: {e}"));
    o.iter()
        .filter(|a| matches!(a.component, horned_owl::model::Component::DeclareClass(_)))
        .count()
}

fn error(xml: &str) -> String {
    match read_rdf_xml(xml.as_bytes()) {
        Ok(o) => panic!("{xml}: {o:?}"),
        Err(e) => e.to_string(),
    }
}

#[test]
fn every_proper_prefix_is_an_error() {
    let xml = format!(
        "<?xml version='1.0'?><!DOCTYPE rdf:RDF [<!ENTITY e \"urn:\">]><!-- c -->\
         {START}{CLASS}<!-- > --><owl:Class rdf:about='&e;C'/></rdf:RDF>"
    );
    assert_eq!(classes(&xml), 2);
    for end in 0..xml.len() {
        error(&xml[..end]);
    }
}

#[test]
fn the_message_says_what_is_missing() {
    assert!(error(&format!("{START}{CLASS}")).contains("cut off"));
    assert!(error(&format!("{START}{CLASS}<!-- </rdf:RDF> -->")).contains("cut off"));
    for nothing in [
        "",
        "<?xml version='1.0'?>\n",
        "<!-- <rdf:RDF></rdf:RDF> -->",
    ] {
        assert!(error(nothing).contains("no root element"));
    }
    // Also where the reader's own error could be repaired.
    let equivalent = "<rdf:Description rdf:about='urn:P'>\
         <owl:equivalentClass rdf:resource='urn:A'/></rdf:Description>";
    assert!(error(&format!("{START}{CLASS}{equivalent}")).contains("cut off"));
    // And where the declarations are gone, so that the reader objects to what is left.
    let undeclared = "<rdf:Description rdf:about='urn:p'>\
         <owl:equivalentProperty rdf:resource='urn:q'/></rdf:Description>";
    let whole = error(&format!("{START}{undeclared}</rdf:RDF>"));
    assert!(!whole.contains("cut off"), "{whole}");
    for cut in ["", START, &format!("{START}{undeclared}")] {
        let message = error(cut);
        assert!(message.ends_with("is it cut off?"), "{message}");
    }
    // An error in the XML is not about the end.
    let mismatch = error(&format!("{START}<owl:Class></owl:Clas>"));
    assert!(!mismatch.contains("cut off"), "{mismatch}");
}

#[test]
fn a_complete_document_is_read() {
    let end = "</rdf:RDF>";
    let comments = "<!-- > <a> --><!----><!-- '\" <owl:Class> --><!--> <x> --><?p > <x> ' ?><?p?>";
    for (what, xml, count) in [
        ("plain", format!("{START}{CLASS}{end}"), 1),
        ("empty", format!("{START}{end}"), 0),
        ("space after", format!("{START}{CLASS}</rdf:RDF \n> \r\n\t"), 1),
        ("comments", format!("{comments}{START}{comments}{CLASS}{comments}{end}{comments}\n"), 1),
        (
            "empty root",
            format!("{}/>", START.strip_suffix('>').unwrap()),
            0,
        ),
        (
            "one node as root",
            CLASS.replacen("<owl:Class", &START.replacen("<rdf:RDF", "<owl:Class", 1).replace('>', ""), 1),
            1,
        ),
        (
            "one empty node as root",
            START.replacen("<rdf:RDF", "<owl:Class rdf:about='urn:A'", 1).replace('>', "/>"),
            1,
        ),
        (
            "brackets in values",
            format!("{START}<owl:Class rdf:about='urn:A' rdfs:label='>/> \"'/><owl:Class rdf:about=\"urn:B\" rdfs:label=\"'></rdf:RDF>\"/>{end}"),
            2,
        ),
        (
            "CDATA",
            format!("{START}<owl:Class rdf:about='urn:A'><rdfs:label><![CDATA[<b> ]] > ' <!-- ]]></rdfs:label></owl:Class>{end}"),
            1,
        ),
        (
            "XML literal",
            format!("{START}<owl:Class rdf:about='urn:A'><rdfs:label rdf:parseType='Literal'><b>x<br/></b></rdfs:label></owl:Class>{end}"),
            1,
        ),
        (
            "entities",
            format!("<!DOCTYPE rdf:RDF [<!ENTITY e \"urn:\"> <!ENTITY f '&e;x'>]>{START}<owl:Class rdf:about='&e;A'><rdfs:label>&e;&lt;b&gt;</rdfs:label></owl:Class>{end}").replace("'&e;x'", "\"&e;x\""),
            1,
        ),
        (
            "tags in the document type",
            format!("<!DOCTYPE rdf:RDF [<!-- <b> <c> -->]>{START}{CLASS}{end}"),
            1,
        ),
        ("byte order mark", format!("\u{feff}{START}{CLASS}{end}"), 1),
    ] {
        assert_eq!(classes(&xml), count, "{what}");
    }
}
