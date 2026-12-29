//! OWL 1 style definitions, `:P owl:unionOf ( :A :B )`, of a name that the graph does not
//! type as `owl:Class`: it is an `rdfs:Class`, or has no type (#775). horned-owl 7 maps such a
//! triple only for a declared class. The OWL API maps it in both cases.
//!
//! The name may also be a data range, an individual or a property. Then the triples stay
//! as they are, and the reader reports them.

use super::{Cells, spine};
use oxrdf::vocab::{rdf, rdfs};
use oxrdf::{NamedNode, NamedNodeRef, NamedOrBlankNode, NamedOrBlankNodeRef, Term, Triple};
use std::collections::{HashMap, HashSet};

const OWL: &str = "http://www.w3.org/2002/07/owl#";
const CLASS: NamedNodeRef<'_> = NamedNodeRef::new_unchecked("http://www.w3.org/2002/07/owl#Class");

type Node<'a> = NamedOrBlankNodeRef<'a>;

fn owl(iri: &str) -> &str {
    iri.strip_prefix(OWL).unwrap_or("")
}

fn definition(t: &Triple) -> bool {
    matches!(
        owl(t.predicate.as_str()),
        "intersectionOf" | "unionOf" | "oneOf" | "complementOf"
    )
}

fn reserved(iri: &str) -> bool {
    [
        OWL,
        "http://www.w3.org/1999/02/22-rdf-syntax-ns#",
        "http://www.w3.org/2000/01/rdf-schema#",
        "http://www.w3.org/2001/XMLSchema#",
    ]
    .iter()
    .any(|ns| iri.starts_with(ns))
}

fn builtin_datatype(iri: NamedNodeRef<'_>) -> bool {
    iri.as_str()
        .starts_with("http://www.w3.org/2001/XMLSchema#")
        || iri == rdfs::LITERAL
        || matches!(owl(iri.as_str()), "real" | "rational")
        || matches!(
            iri.as_str()
                .strip_prefix("http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
            Some("PlainLiteral" | "XMLLiteral" | "langString" | "HTML" | "JSON")
        )
}

fn node(term: &Term) -> Option<Node<'_>> {
    match term {
        Term::NamedNode(n) => Some(n.into()),
        Term::BlankNode(b) => Some(b.into()),
        Term::Literal(_) => None,
    }
}

/// How the graph uses the names, as far as it tells whether one can only be a class.
#[derive(Default)]
struct Uses<'a> {
    /// Typed as a class or a restriction.
    classes: HashSet<Node<'a>>,
    /// Data ranges.
    data: HashSet<Node<'a>>,
    /// If the key is a data range, so are the values.
    implies: HashMap<Node<'a>, Vec<Node<'a>>>,
    /// Candidates with another reading, or with a definition that cannot be read.
    rejected: HashSet<&'a NamedNode>,
}

impl<'a> Uses<'a> {
    fn reject(&mut self, term: &'a Term) {
        if let Term::NamedNode(n) = term {
            self.rejected.insert(n);
        }
    }

    fn reject_subject(&mut self, t: &'a Triple) {
        if let NamedOrBlankNode::NamedNode(n) = &t.subject {
            self.rejected.insert(n);
        }
    }

    fn data(&mut self, term: &'a Term) {
        self.data.extend(node(term));
    }

    fn same_kind(&mut self, subject: Node<'a>, member: &'a Term) {
        let Some(member) = node(member) else {
            return;
        };
        self.implies.entry(subject).or_default().push(member);
        self.implies.entry(member).or_default().push(subject);
        self.builtin(member);
    }

    fn builtin(&mut self, n: Node<'a>) {
        if matches!(n, Node::NamedNode(n) if builtin_datatype(n)) {
            self.data.insert(n);
        }
    }

    /// A declared class is not a data range because it occurs next to one.
    fn spread(&mut self) {
        let mut todo: Vec<_> = self.data.iter().copied().collect();
        while let Some(n) = todo.pop() {
            for &m in self.implies.get(&n).into_iter().flatten() {
                if !self.classes.contains(&m) && self.data.insert(m) {
                    todo.push(m);
                }
            }
        }
    }

    /// Can horned-owl read this operand as a class?
    fn class_operand(&self, term: &Term) -> bool {
        match term {
            Term::NamedNode(n) => {
                !reserved(n.as_str()) || matches!(owl(n.as_str()), "Thing" | "Nothing")
            }
            Term::BlankNode(b) => self.classes.contains(&Node::from(b)),
            Term::Literal(_) => false,
        }
    }

    fn individual_operand(&self, term: &Term) -> bool {
        match term {
            Term::NamedNode(n) => !reserved(n.as_str()),
            Term::BlankNode(b) => {
                let b = Node::from(b);
                !self.classes.contains(&b) && !self.data.contains(&b)
            }
            Term::Literal(_) => false,
        }
    }
}

/// The properties that relate individuals, and those with literal values.
#[derive(Default)]
struct Properties<'a> {
    logical: HashSet<&'a NamedNode>,
    data: HashSet<&'a NamedNode>,
}

impl<'a> Properties<'a> {
    fn new(graph: &'a [Triple]) -> Self {
        let mut annotation = HashSet::new();
        let mut object = HashSet::new();
        let mut literal = HashSet::new();
        let mut p = Self::default();
        for t in graph {
            if let (NamedOrBlankNode::NamedNode(s), Term::NamedNode(o)) = (&t.subject, &t.object)
                && t.predicate == rdf::TYPE
            {
                match owl(o.as_str()) {
                    "AnnotationProperty" | "OntologyProperty" => {
                        annotation.insert(s);
                    }
                    "DatatypeProperty" => {
                        p.logical.insert(s);
                        p.data.insert(s);
                    }
                    "ObjectProperty"
                    | "TransitiveProperty"
                    | "SymmetricProperty"
                    | "AsymmetricProperty"
                    | "ReflexiveProperty"
                    | "IrreflexiveProperty"
                    | "InverseFunctionalProperty" => {
                        p.logical.insert(s);
                        object.insert(s);
                    }
                    "FunctionalProperty" => {
                        p.logical.insert(s);
                    }
                    _ => {}
                }
            }
            if let Term::NamedNode(o) = &t.object
                && owl(t.predicate.as_str()) == "onProperty"
            {
                p.logical.insert(o);
            }
            if matches!(t.object, Term::Literal(_)) && !reserved(t.predicate.as_str()) {
                literal.insert(&t.predicate);
            }
        }
        p.data.extend(
            literal
                .into_iter()
                .filter(|p| !annotation.contains(p) && !object.contains(p)),
        );
        p
    }

    fn is_data(&self, term: &Term) -> bool {
        matches!(term, Term::NamedNode(n) if self.data.contains(n))
    }
}

/// Record what the triple says without looking into lists.
fn record<'a>(
    t: &'a Triple,
    cells: &Cells,
    graph: &[Triple],
    properties: &Properties<'_>,
    uses: &mut Uses<'a>,
) {
    let subject = t.subject.as_ref();
    uses.rejected.insert(&t.predicate);
    if let Term::Literal(l) = &t.object {
        let datatype = l.datatype();
        if !reserved(datatype.as_str()) {
            uses.data.insert(datatype.into());
        }
    }
    if properties.logical.contains(&t.predicate) {
        uses.reject_subject(t);
        uses.reject(&t.object);
        return;
    }
    if t.predicate == rdf::TYPE {
        match &t.object {
            Term::NamedNode(n) if *n == rdfs::DATATYPE || owl(n.as_str()) == "DataRange" => {
                uses.data.insert(subject);
            }
            Term::NamedNode(n)
                if matches!(owl(n.as_str()), "Class" | "Restriction" | "DeprecatedClass") =>
            {
                uses.classes.insert(subject);
            }
            Term::NamedNode(n) if *n == rdfs::CLASS || *n == rdfs::RESOURCE => {}
            // An individual, a property or the ontology.
            _ => uses.reject_subject(t),
        }
        return;
    }
    if t.predicate == rdfs::SUB_CLASS_OF {
        if let Some(sup) = node(&t.object) {
            uses.implies.entry(sup).or_default().push(subject);
            uses.builtin(sup);
        }
        return;
    }
    if t.predicate == rdfs::RANGE && properties.is_data(&Term::from(t.subject.clone())) {
        uses.data(&t.object);
    }
    if t.predicate == rdfs::RANGE || t.predicate == rdfs::DOMAIN {
        uses.reject_subject(t);
        return;
    }
    if t.predicate == rdfs::SUB_PROPERTY_OF {
        uses.reject_subject(t);
        uses.reject(&t.object);
        return;
    }
    let swrl = t
        .predicate
        .as_str()
        .strip_prefix("http://www.w3.org/2003/11/swrl#");
    match swrl.unwrap_or_else(|| owl(t.predicate.as_str())) {
        "equivalentClass" | "complementOf" => uses.same_kind(subject, &t.object),
        "datatypeComplementOf" | "onDatatype" => {
            uses.data.insert(subject);
            uses.data(&t.object);
        }
        "withRestrictions" => {
            uses.data.insert(subject);
        }
        "onDataRange" | "dataRange" => uses.data(&t.object),
        "someValuesFrom" | "allValuesFrom" => {
            if let NamedOrBlankNode::BlankNode(b) = &t.subject
                && cells.get(b).into_iter().flatten().any(|&i| {
                    let t = &graph[i];
                    match owl(t.predicate.as_str()) {
                        "onProperty" => properties.is_data(&t.object),
                        "onProperties" => true,
                        _ => false,
                    }
                })
            {
                uses.data(&t.object);
            }
        }
        "sameAs"
        | "differentFrom"
        | "inverseOf"
        | "equivalentProperty"
        | "propertyDisjointWith" => {
            uses.reject_subject(t);
            uses.reject(&t.object);
        }
        "propertyChainAxiom" => uses.reject_subject(t),
        "hasValue" | "onProperty" | "sourceIndividual" | "targetIndividual"
        | "assertionProperty" | "propertyPredicate" | "argument1" | "argument2" => {
            uses.reject(&t.object);
        }
        _ => {}
    }
}

/// Record the members of the list `t` refers to. `None`: the graph is too repetitive to
/// look at all lists, so that nothing is known.
fn record_list<'a>(
    t: &'a Triple,
    cells: &Cells,
    graph: &'a [Triple],
    remaining: &mut usize,
    uses: &mut Uses<'a>,
) -> Option<()> {
    let predicate = owl(t.predicate.as_str());
    let Term::BlankNode(head) = &t.object else {
        // `rdf:nil`, or no list.
        uses.reject_subject(t);
        return Some(());
    };
    let Some(path) = spine(head, cells, graph, *remaining) else {
        uses.reject_subject(t);
        // A list has no more cells than the graph has triples.
        return (*remaining > graph.len()).then_some(());
    };
    *remaining -= path.len();
    for member in path.into_iter().map(|i| &graph[i].object) {
        match predicate {
            "intersectionOf" | "unionOf" => {
                uses.same_kind(t.subject.as_ref(), member);
                if !uses.class_operand(member) {
                    uses.reject_subject(t);
                }
            }
            "oneOf" => {
                uses.reject(member);
                if matches!(member, Term::Literal(_)) {
                    uses.data.insert(t.subject.as_ref());
                }
                if !uses.individual_operand(member) {
                    uses.reject_subject(t);
                }
            }
            // Individuals or properties.
            _ => uses.reject(member),
        }
    }
    Some(())
}

/// Type the names that such a definition can only make a class as `owl:Class`.
/// Existing triples keep their index.
pub(super) fn declare(graph: &mut Vec<Triple>, cells: &Cells) -> bool {
    let mut candidates: HashSet<&NamedNode> = graph
        .iter()
        .filter(|t| definition(t))
        .filter_map(|t| match &t.subject {
            NamedOrBlankNode::NamedNode(n) if !reserved(n.as_str()) => Some(n),
            _ => None,
        })
        .collect();
    for t in graph.iter() {
        if candidates.is_empty() {
            return false;
        }
        if let NamedOrBlankNode::NamedNode(n) = &t.subject
            && t.predicate == rdf::TYPE
            && matches!(&t.object, Term::NamedNode(c) if *c == CLASS)
        {
            candidates.remove(n);
        }
    }
    let properties = Properties::new(graph);
    let mut uses = Uses::default();
    for t in graph.iter() {
        record(t, cells, graph, &properties, &mut uses);
    }
    // Members of these are classes, so they say nothing about a candidate.
    let disjoint_classes: HashSet<_> = graph
        .iter()
        .filter(|t| {
            t.predicate == rdf::TYPE
                && matches!(&t.object, Term::NamedNode(n) if owl(n.as_str()) == "AllDisjointClasses")
        })
        .map(|t| &t.subject)
        .collect();
    let mut remaining = graph.len().saturating_mul(4).max(1024);
    for t in graph.iter() {
        let known = match owl(t.predicate.as_str()) {
            "intersectionOf" | "unionOf" | "oneOf" | "distinctMembers" | "propertyChainAxiom" => {
                record_list(t, cells, graph, &mut remaining, &mut uses)
            }
            "members" if !disjoint_classes.contains(&t.subject) => {
                record_list(t, cells, graph, &mut remaining, &mut uses)
            }
            "complementOf" => {
                if !uses.class_operand(&t.object) {
                    uses.reject_subject(t);
                }
                Some(())
            }
            _ => Some(()),
        };
        if known.is_none() {
            return false;
        }
    }
    uses.spread();
    let accepted: HashSet<NamedNode> = candidates
        .into_iter()
        .filter(|n| !uses.rejected.contains(n) && !uses.data.contains(&Node::from(*n)))
        .cloned()
        .collect();
    if accepted.is_empty() {
        return false;
    }
    // The mapping to OWL 2 ignores `rdfs:Class` next to `owl:Class` (Table 5).
    for t in graph.iter_mut() {
        if t.predicate == rdf::TYPE
            && matches!(&t.object, Term::NamedNode(c) if *c == rdfs::CLASS)
            && matches!(&t.subject, NamedOrBlankNode::NamedNode(n) if accepted.contains(n))
        {
            t.object = CLASS.into();
        }
    }
    graph.extend(
        accepted
            .into_iter()
            .map(|n| Triple::new(n, rdf::TYPE, CLASS)),
    );
    true
}
