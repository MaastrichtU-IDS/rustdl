//! RDF/XML input shared by the CLI, Python bindings and benchmark runner.
//! Report unmapped content identified by the RDF reader.

mod definitions;
mod header;
mod xml_end;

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

/// Retry incomplete RDF/XML reads and isolate list cells carrying assertions.
/// Preserve partial reads, carrying any remaining uncertainty into conversion.
pub fn read_rdf_xml(src: &[u8]) -> Result<SetOntology<RcStr>, HornedError> {
    let first: Result<(ConcreteRcRDFOntology, _), _> =
        reader::read(&mut &src[..], RDFParserConfiguration::default());
    // The reader takes the end of the file for the end of every open element. What it says about
    // the rest of the ontology is then beside the point. A parser error is about the XML itself.
    if !matches!(first, Err(HornedError::ParserError(..))) {
        xml_end::check(src)?;
    }
    // A failed optional repair must not turn a usable parse into an error.
    let config = RDFParserConfiguration {
        format: Some(RdfFormat::NTriples),
        ..Default::default()
    };
    // parseType="Collection" creates private cells. Only explicit first/rest
    // names can carry extra statements, regardless of the namespace prefix.
    let retry = match &first {
        Ok((_, rest)) => {
            !rest.is_complete() || src.windows(6).any(|w| matches!(w, b":first" | b"<first"))
        }
        Err(_) => true,
    };
    let mut pending = 0;
    let mut repaired = None;
    if retry
        && let Ok(Some(repair)) = retry_graph(src, first.is_err())
        && match &first {
            Ok((_, rest)) => repair.pending > 0 || !rest.is_complete(),
            // Any other error stays one.
            Err(_) => repair.classes || repair.withheld > 0,
        }
    {
        match reader::read(&mut repair.graph.as_slice(), config) {
            Ok(read) => {
                repaired = Some(read);
                pending = repair.withheld;
            }
            // What kept the first read from succeeding is repaired. This is something else.
            Err(e) if first.is_err() => return Err(e),
            Err(_) => pending = repair.pending,
        }
    }
    let (ontology, rest) = match repaired {
        Some(read) => read,
        None => first?,
    };
    let mut result: SetOntology<RcStr> = ontology.into();
    let unresolved = header::recover(&mut result);
    // A literal on an annotation/data collision may have disappeared
    // into metadata. Report the ambiguity without asserting a data fact.
    let mut annotations = HashSet::new();
    let mut data = HashSet::new();
    for ac in &result {
        match &ac.component {
            Component::DeclareAnnotationProperty(p) => {
                annotations.insert(&p.0.0);
            }
            Component::DeclareDataProperty(p) => {
                data.insert(&p.0.0);
            }
            _ => {}
        }
    }
    let collisions = data
        .iter()
        .filter(|iri| {
            annotations.contains(*iri) || horned_owl::vocab::is_annotation_builtin(iri.as_ref())
        })
        .count();
    // The parser has already collapsed some structures, so count those
    // separately rather than guessing how many source triples they represent.
    let triples = pending
        + rest.simple.len()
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
    for (iri, count) in [
        (TRIPLES, triples),
        (STRUCTURES, structures),
        (HEADER, unresolved),
        (PUNNING, collisions),
    ] {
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
const PUNNING: &str = "urn:rustdl:parse:annotation-data-punning";
const HEADER: &str = "urn:rustdl:parse:logical-header";
const TRIPLES: &str = "urn:rustdl:parse:unmapped-triples";
const STRUCTURES: &str = "urn:rustdl:parse:unmapped-structures";

/// What the reader left out, if `component` is the note it leaves about that: kind, number.
pub fn diagnostic<A: ForIRI>(component: &Component<A>) -> Option<(&'static str, u32)> {
    let Component::OntologyAnnotation(a) = component else {
        return None;
    };
    let kind = match a.0.ap.0.as_ref() {
        PUNNING => "RDF/XML: conflicting annotation and data property declarations",
        HEADER => "RDF/XML: unresolved logical ontology annotations",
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
        )
    )
}

type Cells = HashMap<BlankNode, Vec<usize>>;

enum Walk {
    /// The `rdf:first` triples of the list.
    Members(Vec<usize>),
    Malformed,
    /// The graph is too repetitive to look at all lists, and this one is too long for the rest.
    Exhausted,
}

// Many names can refer to one list, or into it. So limit the cells handed out, and
// follow every cell only once to know which lists are malformed, or too long.
struct Lists<'g> {
    cells: &'g Cells,
    remaining: usize,
    /// The number of cells up to `rdf:nil`, or `None` if the list does not get there.
    lengths: HashMap<BlankNode, Option<usize>>,
    #[cfg(test)]
    steps: usize,
}

impl<'g> Lists<'g> {
    fn new(cells: &'g Cells, graph: &[Triple]) -> Self {
        Self {
            cells,
            remaining: graph.len().saturating_mul(4).max(1024),
            lengths: HashMap::new(),
            #[cfg(test)]
            steps: 0,
        }
    }

    fn length(&mut self, head: &BlankNode, graph: &[Triple]) -> Option<usize> {
        let mut path = Vec::new();
        let mut id = head;
        let mut length = loop {
            if let Some(&known) = self.lengths.get(id) {
                break known;
            }
            #[cfg(test)]
            {
                self.steps += 1;
            }
            // Until the end is known. A list that comes back here is a cycle.
            self.lengths.insert(id.clone(), None);
            path.push(id);
            match self.cell(id, graph) {
                Some((_, Term::NamedNode(end))) if *end == rdf::NIL => break Some(0),
                Some((_, Term::BlankNode(next))) => id = next,
                _ => break None,
            }
        };
        if length.is_some() {
            for id in path.into_iter().rev() {
                length = length.map(|n| n + 1);
                self.lengths.insert(id.clone(), length);
            }
        }
        length
    }

    // Validate before changing any reference. Keep indices so members retain
    // their original identities, including anonymous individuals.
    fn walk(&mut self, head: &BlankNode, graph: &[Triple]) -> Walk {
        let Some(length) = self.length(head, graph) else {
            return Walk::Malformed;
        };
        // A list that does not fit must not use up what shorter ones need.
        let Some(remaining) = self.remaining.checked_sub(length) else {
            return Walk::Exhausted;
        };
        self.remaining = remaining;
        let mut path = Vec::with_capacity(length);
        let mut id = head;
        while let Some((first, rest)) = self.cell(id, graph) {
            path.push(first);
            let Term::BlankNode(next) = rest else { break };
            id = next;
        }
        Walk::Members(path)
    }

    fn cell<'a>(&self, id: &BlankNode, graph: &'a [Triple]) -> Option<(usize, &'a Term)> {
        let (mut first, mut rest) = (None, None);
        for &i in self.cells.get(id)? {
            let triple = &graph[i];
            if triple.predicate == rdf::FIRST && first.is_none() {
                first = Some(i);
            } else if triple.predicate == rdf::REST && rest.is_none() {
                rest = Some(&triple.object);
            } else if !(triple.predicate == rdf::TYPE
                && matches!(&triple.object, Term::NamedNode(n) if *n == rdf::LIST))
            {
                return None;
            }
        }
        first.zip(rest)
    }
}

// Index reified axioms by the complete triple, not just the shared target.
fn annotation_targets(cells: &Cells, graph: &[Triple]) -> HashMap<Triple, Vec<usize>> {
    let mut targets = HashMap::<Triple, Vec<usize>>::new();
    for indices in cells.values() {
        let (mut source, mut property, mut target) = (None, None, None);
        for &i in indices {
            let t = &graph[i];
            match t.predicate.as_str() {
                "http://www.w3.org/2002/07/owl#annotatedSource" => source = Some(&t.object),
                "http://www.w3.org/2002/07/owl#annotatedProperty" => property = Some(&t.object),
                "http://www.w3.org/2002/07/owl#annotatedTarget" => target = Some(i),
                _ => {}
            }
        }
        if let (Some(s), Some(Term::NamedNode(p)), Some(i)) = (source, property, target)
            && list_predicate(p.as_str())
            && let Ok(subject) = NamedOrBlankNode::try_from(s.clone())
        {
            targets
                .entry(Triple::new(subject, p.clone(), graph[i].object.clone()))
                .or_default()
                .push(i);
        }
    }
    targets
}

fn list_structure(t: &Triple) -> bool {
    t.predicate == rdf::FIRST
        || t.predicate == rdf::REST
        || (t.predicate == rdf::TYPE
            && matches!(&t.object, Term::NamedNode(n)
            if *n == rdf::LIST || n.as_str() == "http://www.w3.org/2003/11/swrl#AtomList"))
}

// stitch_seqs consumes the whole blank node, including trailing assertions.
// Give only the structural list edges a private identity. All other uses
// (including occurrences as a member) keep the original anonymous subject.
// The regular reader then maps its axioms or reports the unmapped residue.
fn isolate_cells(graph: &mut [Triple], cells: &mut Cells, pending: &mut usize) {
    let mut moved = HashMap::new();
    for (id, indices) in cells.iter() {
        if indices.len() < 3
            || !indices.iter().any(|&i| graph[i].predicate == rdf::FIRST)
            || !indices.iter().any(|&i| graph[i].predicate == rdf::REST)
        {
            continue;
        }
        let extras = indices
            .iter()
            .filter(|&&i| !list_structure(&graph[i]))
            .count();
        if extras > 0 {
            *pending += extras;
            moved.insert(id.clone(), BlankNode::default());
        }
    }
    if moved.is_empty() {
        return;
    }
    let mut targets = annotation_targets(cells, graph);
    cells.clear();
    for i in 0..graph.len() {
        let t = &graph[i];
        if (t.predicate == rdf::REST
            || list_predicate(t.predicate.as_str())
            || matches!(
                t.predicate
                    .as_str()
                    .strip_prefix("http://www.w3.org/2003/11/swrl#"),
                Some("head" | "body" | "arguments")
            ))
            && let Term::BlankNode(old) = &t.object
            && let Some(new) = moved.get(old)
        {
            if let Some(indices) = targets.remove(t) {
                for j in indices {
                    graph[j].object = new.clone().into();
                }
            }
            graph[i].object = new.clone().into();
        }
        let t = &mut graph[i];
        if list_structure(t)
            && let NamedOrBlankNode::BlankNode(id) = &t.subject
            && let Some(new) = moved.get(id)
        {
            t.subject = new.clone().into();
        }
        if let NamedOrBlankNode::BlankNode(id) = &t.subject {
            cells.entry(id.clone()).or_default().push(i);
        }
    }
}

struct Repair {
    /// N-Triples.
    graph: Vec<u8>,
    /// Statements on list cells, which the first read may have lost without a sign.
    pending: usize,
    /// Were names typed as classes?
    classes: bool,
    /// Triples left out of the graph because the reader refuses a file with them.
    withheld: usize,
}

// horned-owl 7 consumes a collection on first use (retrieve_to_seq).
// Copy only the first/rest spine for subsequent OWL references. In particular
// never copy a member: it may be an anonymous individual or a restriction.
// `refused`: the reader returned an error for this graph.
fn retry_graph(src: &[u8], refused: bool) -> Result<Option<Repair>, HornedError> {
    let mut pending = 0;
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
        triples.push(t);
    }
    isolate_cells(&mut triples, &mut cells, &mut pending);
    for (index, t) in triples.iter().enumerate() {
        if let Term::BlankNode(id) = &t.object
            && list_predicate(t.predicate.as_str())
            && !seen.insert(id.clone())
        {
            repeats.push((index, id.clone()));
        }
    }
    // First, so that the new classes count as schema subjects.
    let classes = definitions::declare(&mut triples, &cells);
    let withheld = if refused {
        definitions::refused(&triples)
    } else {
        HashSet::new()
    };
    let mut changed = classes || !withheld.is_empty() || pending > 0;
    changed |= restore_annotation_declarations(&mut triples);
    if !repeats.is_empty() {
        let mut targets = annotation_targets(&cells, &triples);
        let mut lists = Lists::new(&cells, &triples);
        for (index, head) in repeats {
            let Walk::Members(path) = lists.walk(&head, &triples) else {
                continue;
            };
            let mut tail = Term::from(rdf::NIL);
            for i in path.into_iter().rev() {
                let fresh = BlankNode::default();
                triples.push(Triple::new(
                    fresh.clone(),
                    rdf::FIRST,
                    triples[i].object.clone(),
                ));
                triples.push(Triple::new(fresh.clone(), rdf::REST, tail));
                tail = fresh.into();
            }
            if let Some(indices) = targets.remove(&triples[index]) {
                for i in indices {
                    triples[i].object = tail.clone();
                }
            }
            triples[index].object = tail;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    let mut out = RdfSerializer::from_format(RdfFormat::NTriples).for_writer(Vec::new());
    for (i, triple) in triples.iter().enumerate() {
        if !withheld.contains(&i) {
            out.serialize_triple(triple)?;
        }
    }
    Ok(Some(Repair {
        graph: out.finish()?,
        pending,
        classes,
        withheld: withheld.len(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_list_predicate_gets_distinct_heads_and_preserves_members() -> Result<(), HornedError> {
        for name in [
            "unionOf",
            "oneOf",
            "disjointUnionOf",
            "members",
            "distinctMembers",
            "hasKey",
        ] {
            let xml = format!(
                r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#">
                <rdf:Description rdf:about="urn:a"><owl:{name} rdf:nodeID="head"/></rdf:Description>
                <rdf:Description rdf:about="urn:b"><owl:{name} rdf:nodeID="head"/></rdf:Description>
                <rdf:List rdf:nodeID="head"><rdf:first rdf:nodeID="member"/><rdf:rest rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/></rdf:List>
                </rdf:RDF>"#
            );
            let graph = retry_graph(xml.as_bytes(), false)?
                .ok_or_else(|| HornedError::invalid(format!("no repair for {name}")))?;
            let triples = RdfParser::from_format(RdfFormat::NTriples)
                .for_reader(graph.graph.as_slice())
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| HornedError::invalid(e.to_string()))?;
            let heads: HashSet<_> = triples
                .iter()
                .filter(|t| t.predicate.as_str().ends_with(name))
                .map(|t| &t.object)
                .collect();
            assert_eq!(heads.len(), 2, "{name}");
            let members: Vec<_> = triples
                .iter()
                .filter(|t| t.predicate == rdf::FIRST)
                .map(|t| &t.object)
                .collect();
            assert_eq!(members.len(), 2);
            assert_eq!(members[0], members[1]);
        }
        Ok(())
    }

    #[test]
    fn swrl_atom_list_type_is_structural() -> Result<(), HornedError> {
        let xml = br#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
             xmlns:swrl="http://www.w3.org/2003/11/swrl#">
            <swrl:AtomList><rdf:first rdf:nodeID="atom"/>
            <rdf:rest rdf:resource="http://www.w3.org/1999/02/22-rdf-syntax-ns#nil"/></swrl:AtomList>
            </rdf:RDF>"#;
        assert!(retry_graph(xml, false)?.is_none());
        Ok(())
    }

    fn cells(graph: &[Triple]) -> Cells {
        let mut cells = Cells::new();
        for (i, t) in graph.iter().enumerate() {
            if let NamedOrBlankNode::BlankNode(id) = &t.subject {
                cells.entry(id.clone()).or_default().push(i);
            }
        }
        cells
    }

    /// A list of `n` cells, with the last `rdf:rest` as given.
    fn list(n: usize, end: &Term) -> (Vec<BlankNode>, Vec<Triple>) {
        let ids: Vec<_> = (0..n).map(|_| BlankNode::default()).collect();
        let mut graph = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            graph.push(Triple::new(id.clone(), rdf::FIRST, rdf::NIL));
            let rest = ids
                .get(i + 1)
                .map_or_else(|| end.clone(), |n| n.clone().into());
            graph.push(Triple::new(id.clone(), rdf::REST, rest));
        }
        (ids, graph)
    }

    #[test]
    fn a_malformed_list_is_followed_once() {
        const N: usize = 1000;
        let (ids, open) = list(N, &rdf::TYPE.into_owned().into());
        let mut cycle = open.clone();
        cycle[2 * N - 1].object = ids[N / 2].clone().into();
        for graph in [open, cycle] {
            let cells = cells(&graph);
            let mut lists = Lists::new(&cells, &graph);
            let before = lists.remaining;
            // From the end, from the start, and all from the same cell.
            for id in ids.iter().rev().chain(&ids).chain([&ids[0]; N]) {
                assert!(matches!(lists.walk(id, &graph), Walk::Malformed));
            }
            assert_eq!((lists.steps, lists.remaining), (N, before));
        }
    }

    #[test]
    fn a_long_list_leaves_room_for_a_short_one() {
        const N: usize = 1000;
        let nil = rdf::NIL.into_owned().into();
        let (long, mut graph) = list(N, &nil);
        let (short, more) = list(2, &nil);
        graph.extend(more);
        let cells = cells(&graph);
        let mut lists = Lists::new(&cells, &graph);
        for i in 0..20 {
            match lists.walk(&long[0], &graph) {
                Walk::Members(path) => assert!(i < 8 && path.len() == N),
                Walk::Exhausted => assert!(i >= 8),
                Walk::Malformed => unreachable!(),
            }
        }
        for _ in 0..2 {
            assert!(matches!(lists.walk(&short[0], &graph), Walk::Members(p) if p.len() == 2));
        }
        assert_eq!(lists.steps, N + 2);
    }

    #[test]
    fn many_heads_into_one_long_list_take_linear_time() {
        const N: usize = 1000;
        let (ids, graph) = list(N, &rdf::NIL.into_owned().into());
        let cells = cells(&graph);
        for backwards in [false, true] {
            let mut lists = Lists::new(&cells, &graph);
            let budget = lists.remaining;
            let mut members = 0;
            for i in 0..N {
                let i = if backwards { N - 1 - i } else { i };
                match lists.walk(&ids[i], &graph) {
                    Walk::Members(path) => {
                        assert_eq!(path.len(), N - i);
                        members += path.len();
                    }
                    Walk::Exhausted => {}
                    Walk::Malformed => unreachable!(),
                }
            }
            assert_eq!(lists.steps, N);
            assert_eq!(members, budget - lists.remaining);
        }
    }

    #[test]
    fn cycle_and_copy_limit_are_independent() {
        let id = BlankNode::default();
        let mut graph = vec![
            Triple::new(id.clone(), rdf::FIRST, rdf::NIL),
            Triple::new(id.clone(), rdf::REST, id.clone()),
        ];
        let cells = HashMap::from([(id.clone(), vec![0, 1])]);
        let walk = |graph: &[Triple], remaining| {
            let mut lists = Lists::new(&cells, graph);
            lists.remaining = remaining;
            lists.walk(&id, graph)
        };
        assert!(matches!(walk(&graph, 16), Walk::Malformed));
        graph[1].object = rdf::NIL.into();
        assert!(matches!(walk(&graph, 0), Walk::Exhausted));
        assert!(matches!(walk(&graph, 1), Walk::Members(p) if p == [0]));
    }
}
