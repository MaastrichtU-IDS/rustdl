//! RDF/XML input shared by the CLI, Python bindings and benchmark runner.
//! Never expose a partial ontology as if all its axioms had been read.

use horned_owl::error::HornedError;
use horned_owl::io::RDFParserConfiguration;
use horned_owl::io::rdf::reader::{self, ConcreteRcRDFOntology};
use horned_owl::model::{
    Annotation, AnnotationSet, AnnotationValue, Build, Component, ForIRI, Literal, MutableOntology,
    OntologyAnnotation, RcStr,
};
use horned_owl::ontology::set::SetOntology;
use oxrdf::vocab::rdf;
use oxrdf::{BlankNode, NamedNodeRef, NamedOrBlankNode, Term, Triple};
use oxrdfio::{RdfFormat, RdfParser, RdfSerializer};
use std::collections::{HashMap, HashSet};

/// Read RDF/XML, retrying an incomplete parse with private list spines.
/// Preserve partial reads, carrying any remaining uncertainty into conversion.
pub fn read_rdf_xml(src: &[u8]) -> Result<SetOntology<RcStr>, HornedError> {
    let (mut ontology, mut rest): (ConcreteRcRDFOntology, _) =
        reader::read(&mut &src[..], RDFParserConfiguration::default())?;
    if rest.is_complete() {
        return Ok(ontology.into());
    }
    // A failed optional repair must not turn a usable parse into an error.
    let config = RDFParserConfiguration {
        format: Some(RdfFormat::NTriples),
        ..Default::default()
    };
    if let Ok(Some(bytes)) = retry_graph(src)
        && let Ok(repaired) = reader::read(&mut bytes.as_slice(), config)
    {
        (ontology, rest) = repaired;
    }
    let mut result: SetOntology<RcStr> = ontology.into();
    // The parser has already collapsed some structures, so count those
    // separately rather than guessing how many source triples they represent.
    let triples = rest.simple.len()
        + rest
            .bnode
            .iter()
            .map(|b| b.vec_triple().len())
            .sum::<usize>();
    let structures = rest.bnode_seq.len()
        + rest.class_expression.len()
        + rest.object_property_expression.len()
        + rest.data_range.len()
        + rest.atom.len()
        + rest.ann_map.len();
    let b = Build::new_rc();
    for (iri, count) in [(TRIPLES, triples), (STRUCTURES, structures)] {
        if count > 0 {
            result.insert(OntologyAnnotation(Annotation {
                ap: b.annotation_property(iri),
                av: AnnotationValue::Literal(Literal::Simple {
                    literal: count.to_string(),
                }),
                ann: AnnotationSet::default(),
            }));
        }
    }
    Ok(result)
}

// SetOntology has no sidecar. Carry diagnostics as nonlogical ontology
// annotations so they survive cloning and repeated conversion without global
// state. A source using these reserved IRIs can only *withhold* a guarantee.
const TRIPLES: &str = "urn:rustdl:parse:unmapped-triples";
const STRUCTURES: &str = "urn:rustdl:parse:unmapped-structures";

pub(crate) fn diagnostic<A: ForIRI>(component: &Component<A>) -> Option<(&'static str, u32)> {
    let Component::OntologyAnnotation(a) = component else {
        return None;
    };
    let kind = match a.0.ap.0.as_ref() {
        TRIPLES => "RDF/XML: unmapped triples",
        STRUCTURES => "RDF/XML: unmapped structures",
        _ => return None,
    };
    let AnnotationValue::Literal(Literal::Simple { literal }) = &a.0.av else {
        return None;
    };
    Some((kind, literal.parse().unwrap_or(u32::MAX)))
}

// Infer only undeclared string metadata on explicitly declared schema
// subjects. Inspect the entire graph, including triples already consumed.
fn restore_annotation_declarations(triples: &mut Vec<Triple>) -> bool {
    let mut schema = HashSet::new();
    let mut excluded = HashSet::new();
    for t in triples.iter() {
        if let NamedOrBlankNode::NamedNode(n) = &t.subject {
            excluded.insert(n);
        }
        if let Term::NamedNode(n) = &t.object {
            excluded.insert(n);
            if t.predicate == rdf::TYPE && schema_type(n.as_str()) {
                schema.insert(&t.subject);
            }
        }
    }
    // Punning or a class assertion makes the subject ambiguous.
    for t in triples.iter().filter(|t| t.predicate == rdf::TYPE) {
        if !matches!(&t.object, Term::NamedNode(n) if schema_type(n.as_str())
            || n.as_str() == "http://www.w3.org/1999/02/22-rdf-syntax-ns#Property"
            || matches!(n.as_str().strip_prefix("http://www.w3.org/2002/07/owl#"),
                Some("TransitiveProperty" | "SymmetricProperty" | "AsymmetricProperty" |
                "ReflexiveProperty" | "IrreflexiveProperty" | "FunctionalProperty" | "InverseFunctionalProperty")))
        {
            schema.remove(&t.subject);
        }
    }
    let mut candidates = HashSet::new();
    for t in triples.iter() {
        let p = &t.predicate;
        if excluded.contains(p) {
            continue;
        }
        if !matches!(t.subject, NamedOrBlankNode::NamedNode(_))
            || !schema.contains(&t.subject)
            || !matches!(&t.object, Term::Literal(l) if l.datatype() == oxrdf::vocab::xsd::STRING || l.language().is_some())
            || [
                "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
                "http://www.w3.org/2000/01/rdf-schema#",
                "http://www.w3.org/2002/07/owl#",
                "http://www.w3.org/2001/XMLSchema#",
            ]
            .iter()
            .any(|ns| p.as_str().starts_with(ns))
        {
            excluded.insert(p);
            candidates.remove(p);
        } else {
            candidates.insert(p);
        }
    }
    let additions: Vec<_> = candidates
        .into_iter()
        .map(|p| {
            Triple::new(
                p.clone(),
                rdf::TYPE,
                NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#AnnotationProperty"),
            )
        })
        .collect();
    if additions.is_empty() {
        return false;
    }
    triples.extend(additions);
    true
}

fn schema_type(iri: &str) -> bool {
    matches!(
        iri.strip_prefix("http://www.w3.org/2002/07/owl#"),
        Some("Class" | "Ontology" | "ObjectProperty" | "DatatypeProperty" | "AnnotationProperty")
    ) || iri == "http://www.w3.org/2000/01/rdf-schema#Datatype"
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
    if !restore_annotation_declarations(&mut triples) && repeats.is_empty() {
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
