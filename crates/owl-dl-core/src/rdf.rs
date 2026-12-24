//! RDF/XML input shared by the CLI, Python bindings and benchmark runner.
//! Never expose a partial ontology as if all its axioms had been read.

use horned_owl::error::HornedError;
use horned_owl::io::RDFParserConfiguration;
use horned_owl::io::rdf::reader::{self, ConcreteRcRDFOntology};
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use oxrdf::vocab::rdf;
use oxrdf::{BlankNode, NamedNodeRef, NamedOrBlankNode, Term, Triple};
use oxrdfio::{RdfFormat, RdfParser, RdfSerializer};
use std::collections::{HashMap, HashSet};

/// Read RDF/XML, retrying an incomplete parse with private list spines.
/// Returns an error if any part of the graph is still unaccounted for.
pub fn read_rdf_xml(src: &[u8]) -> Result<SetOntology<RcStr>, HornedError> {
    let (ontology, rest): (ConcreteRcRDFOntology, _) =
        reader::read(&mut &src[..], RDFParserConfiguration::default())?;
    if rest.is_complete() {
        return Ok(ontology.into());
    }
    drop(ontology);
    drop(rest);
    if let Some(bytes) = retry_graph(src)? {
        let config = RDFParserConfiguration {
            format: Some(RdfFormat::NTriples),
            ..Default::default()
        };
        let (ontology, rest): (ConcreteRcRDFOntology, _) =
            reader::read(&mut bytes.as_slice(), config)?;
        if rest.is_complete() {
            return Ok(ontology.into());
        }
    }
    Err(HornedError::invalid(
        "incomplete RDF/XML parse: unmapped RDF content may contain logical axioms; try OWL Functional Syntax",
    ))
}

const DC_IDENTIFIER: NamedNodeRef<'_> =
    NamedNodeRef::new_unchecked("http://purl.org/dc/elements/1.1/identifier");

// SIO uses undeclared dc:identifier on the ontology and its schema.
// Supply the annotation declaration only for that unambiguous graph shape.
// Inspect even triples the first parse consumed, including ontology annotations.
fn restore_identifier_declaration(triples: &mut Vec<Triple>) -> bool {
    let mut subjects = HashSet::new();
    let mut individuals = HashSet::new();
    for t in triples.iter() {
        // Any mention in a declaration, restriction, key, etc. rules out recovery.
        if matches!(&t.subject, NamedOrBlankNode::NamedNode(n) if *n == DC_IDENTIFIER)
            || matches!(&t.object, Term::NamedNode(n) if *n == DC_IDENTIFIER)
        {
            return false;
        }
        if t.predicate == rdf::TYPE
            && matches!(&t.object, Term::NamedNode(n) if n.as_str() == "http://www.w3.org/2002/07/owl#NamedIndividual")
        {
            individuals.insert(&t.subject);
        }
        if t.predicate == DC_IDENTIFIER {
            let (NamedOrBlankNode::NamedNode(subject), Term::Literal(value)) =
                (&t.subject, &t.object)
            else {
                return false;
            };
            if value.datatype() != oxrdf::vocab::xsd::STRING {
                return false;
            }
            subjects.insert(subject);
        }
    }
    if subjects.is_empty() {
        return false;
    }
    for t in triples.iter().filter(|t| t.predicate == rdf::TYPE) {
        let (NamedOrBlankNode::NamedNode(subject), Term::NamedNode(kind)) = (&t.subject, &t.object)
        else {
            continue;
        };
        match kind.as_str().strip_prefix("http://www.w3.org/2002/07/owl#") {
            _ if individuals.contains(&t.subject) => {}
            Some(
                "Class" | "Ontology" | "ObjectProperty" | "DatatypeProperty" | "AnnotationProperty",
            ) => {
                subjects.remove(subject);
            }
            _ if kind.as_str() == "http://www.w3.org/2000/01/rdf-schema#Datatype" => {
                subjects.remove(subject);
            }
            _ => {}
        }
    }
    if !subjects.is_empty() {
        return false;
    }
    triples.push(Triple::new(
        DC_IDENTIFIER,
        rdf::TYPE,
        NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#AnnotationProperty"),
    ));
    true
}

fn list_predicate(iri: &str) -> bool {
    matches!(
        iri.strip_prefix("http://www.w3.org/2002/07/owl#"),
        Some(
            "intersectionOf"
                | "unionOf"
                | "oneOf"
                | "disjointUnionOf"
                | "members"
                | "distinctMembers"
                | "propertyChainAxiom"
                | "hasKey"
                | "withRestrictions"
        )
    )
}

// horned-owl 7 consumes a collection on first use (retrieve_to_seq).
// Copy only the first/rest spine for subsequent OWL references. In particular
// never copy a member: it may be an anonymous individual or a restriction.
fn retry_graph(src: &[u8]) -> Result<Option<Vec<u8>>, HornedError> {
    let mut triples = Vec::<Triple>::new();
    let mut cells = HashMap::<BlankNode, Vec<usize>>::new();
    let mut seen = HashSet::new();
    let mut repeats = Vec::new();
    for quad in RdfParser::from_format(RdfFormat::RdfXml).for_reader(src) {
        let t: Triple = quad
            .map_err(|e| HornedError::invalid(e.to_string()))?
            .into();
        if let NamedOrBlankNode::BlankNode(id) = &t.subject {
            cells.entry(id.clone()).or_default().push(triples.len());
        }
        if let Term::BlankNode(id) = &t.object
            && list_predicate(t.predicate.as_str())
            && !seen.insert(id.clone())
        {
            repeats.push((triples.len(), id.clone()));
        }
        triples.push(t);
    }
    if !restore_identifier_declaration(&mut triples) && repeats.is_empty() {
        return Ok(None);
    }
    // Bound the retry even for cyclic or very widely shared lists.
    let mut remaining = triples.len();
    for (index, mut original) in repeats {
        let mut fresh = BlankNode::default();
        triples[index].object = fresh.clone().into();
        loop {
            let Some(indices) = cells.get(&original) else {
                return Ok(None);
            };
            let &[a, b] = indices.as_slice() else {
                return Ok(None);
            };
            let (first, rest) = if triples[a].predicate == rdf::FIRST {
                (a, b)
            } else {
                (b, a)
            };
            if triples[first].predicate != rdf::FIRST
                || triples[rest].predicate != rdf::REST
                || remaining == 0
            {
                return Ok(None);
            }
            remaining -= 1;
            triples.push(Triple::new(
                fresh.clone(),
                rdf::FIRST,
                triples[first].object.clone(),
            ));
            match triples[rest].object.clone() {
                Term::NamedNode(end) if end == rdf::NIL => {
                    triples.push(Triple::new(fresh, rdf::REST, rdf::NIL));
                    break;
                }
                Term::BlankNode(next) => {
                    original = next;
                    let tail = BlankNode::default();
                    triples.push(Triple::new(fresh, rdf::REST, tail.clone()));
                    fresh = tail;
                }
                _ => return Ok(None),
            }
        }
    }
    let mut out = RdfSerializer::from_format(RdfFormat::NTriples).for_writer(Vec::new());
    for triple in &triples {
        out.serialize_triple(triple)?;
    }
    Ok(Some(out.finish()?))
}
