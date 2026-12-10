//! horned-owl 4.0's RDF reader did not read `owl:AllDisjointClasses` or
//! `owl:AllDisjointProperties`: the axioms vanished with no dropped-axiom signal, so an
//! inconsistent RDF/XML ontology came back consistent.

#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::rdf::reader::{ConcreteRcRDFOntology, read as read_rdf};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::is_consistent;
use std::io::Cursor;

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        r#"<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
         xmlns:owl="http://www.w3.org/2002/07/owl#"
         xmlns="http://example.org/o#" xml:base="http://example.org/o">
  <owl:Ontology rdf:about="http://example.org/o"/>
{body}
</rdf:RDF>"#
    );
    let (o, _): (ConcreteRcRDFOntology, _) =
        read_rdf(&mut Cursor::new(src), ParserConfiguration::default().into())
            .expect("parse RDF/XML");
    o.into()
}

#[test]
fn all_disjoint_classes_is_read() {
    let o = onto(
        r##"  <owl:Class rdf:about="#A"/>
  <owl:Class rdf:about="#B"/>
  <owl:Class rdf:about="#C"/>
  <owl:NamedIndividual rdf:about="#x">
    <rdf:type rdf:resource="#A"/>
    <rdf:type rdf:resource="#B"/>
  </owl:NamedIndividual>
  <rdf:Description>
    <rdf:type rdf:resource="http://www.w3.org/2002/07/owl#AllDisjointClasses"/>
    <owl:members rdf:parseType="Collection">
      <rdf:Description rdf:about="#A"/>
      <rdf:Description rdf:about="#B"/>
      <rdf:Description rdf:about="#C"/>
    </owl:members>
  </rdf:Description>"##,
    );
    assert!(!is_consistent(&o).unwrap());
}

#[test]
fn all_disjoint_properties_is_read() {
    let o = onto(
        r##"  <owl:ObjectProperty rdf:about="#p"/>
  <owl:ObjectProperty rdf:about="#q"/>
  <owl:ObjectProperty rdf:about="#r"/>
  <owl:NamedIndividual rdf:about="#y"/>
  <owl:NamedIndividual rdf:about="#x">
    <p rdf:resource="#y"/>
    <q rdf:resource="#y"/>
  </owl:NamedIndividual>
  <rdf:Description>
    <rdf:type rdf:resource="http://www.w3.org/2002/07/owl#AllDisjointProperties"/>
    <owl:members rdf:parseType="Collection">
      <rdf:Description rdf:about="#p"/>
      <rdf:Description rdf:about="#q"/>
      <rdf:Description rdf:about="#r"/>
    </owl:members>
  </rdf:Description>"##,
    );
    assert!(!is_consistent(&o).unwrap());
}
