//! OWL 1 style definitions, `:P owl:unionOf ( :A :B )`, and `:P owl:equivalentClass …`, of a
//! name that the graph does not type as `owl:Class`: it is an `rdfs:Class`, or has no
//! type (#775). horned-owl 7 maps such a definition only for a declared class, and refuses the
//! whole file for such an equivalence. The OWL API maps both.
//!
//! The name may also be a data range or a property, or, if it has no class type, an individual.
//! Then definitions stay as they are, and the reader reports them. Equivalences are left
//! out, and counted.

use super::{Cells, Lists, Walk};
use oxrdf::vocab::{rdf, rdfs};
use oxrdf::{
    BlankNode, NamedNode, NamedNodeRef, NamedOrBlankNode, NamedOrBlankNodeRef, Term, Triple,
};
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

fn equivalence(t: &Triple) -> bool {
    owl(t.predicate.as_str()) == "equivalentClass"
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
    /// Typed as a class, in RDFS or OWL.
    typed: HashSet<&'a NamedNode>,
    /// Used as an individual. That is no objection to a name typed as a class.
    individuals: HashSet<&'a NamedNode>,
    /// `owl:equivalentClass`, in both directions.
    equivalent: HashMap<Node<'a>, Vec<Node<'a>>>,
    /// Properties, and candidates with a definition that cannot be read.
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

    fn individual(&mut self, term: &'a Term) {
        if let Term::NamedNode(n) = term {
            self.individuals.insert(n);
        }
    }

    fn individual_subject(&mut self, t: &'a Triple) {
        if let NamedOrBlankNode::NamedNode(n) = &t.subject {
            self.individuals.insert(n);
        }
    }

    /// Both sides of an equivalence without types can as well be datatypes. So start from names
    /// that something makes a class, and follow the equivalences.
    fn known_classes(&self, graph: &'a [Triple]) -> HashSet<Node<'a>> {
        let mut todo: Vec<Node<'a>> = self.typed.iter().map(|n| Node::from(*n)).collect();
        todo.extend(self.classes.iter().copied());
        todo.extend(
            graph
                .iter()
                .filter(|t| definition(t))
                .filter_map(|t| match &t.subject {
                    NamedOrBlankNode::NamedNode(n) if self.is_class(n) => Some(Node::from(n)),
                    _ => None,
                }),
        );
        todo.extend(self.equivalent.keys().copied().filter(
            |n| matches!(n, Node::NamedNode(n) if matches!(owl(n.as_str()), "Thing" | "Nothing")),
        ));
        let mut known: HashSet<_> = todo.iter().copied().collect();
        while let Some(n) = todo.pop() {
            for &m in self.equivalent.get(&n).into_iter().flatten() {
                if known.insert(m) {
                    todo.push(m);
                }
            }
        }
        known
    }

    fn is_class(&self, n: &NamedNode) -> bool {
        !self.rejected.contains(n)
            && !self.data.contains(&Node::from(n))
            && (self.typed.contains(n) || !self.individuals.contains(n))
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
        self.builtin(subject);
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
    /// The restrictions whose values are literals, as those on several properties always are.
    restrictions: HashSet<&'a BlankNode>,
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
        for t in graph {
            if let NamedOrBlankNode::BlankNode(b) = &t.subject
                && match owl(t.predicate.as_str()) {
                    "onProperty" => p.is_data(&t.object),
                    "onProperties" => true,
                    _ => false,
                }
            {
                p.restrictions.insert(b);
            }
        }
        p
    }

    fn is_data(&self, term: &Term) -> bool {
        matches!(term, Term::NamedNode(n) if self.data.contains(n))
    }
}

/// Record what the triple says without looking into lists.
fn record<'a>(t: &'a Triple, properties: &Properties<'_>, uses: &mut Uses<'a>) {
    let subject = t.subject.as_ref();
    uses.rejected.insert(&t.predicate);
    if let Term::Literal(l) = &t.object {
        let datatype = l.datatype();
        if !reserved(datatype.as_str()) {
            uses.data.insert(datatype.into());
        }
    }
    if properties.logical.contains(&t.predicate) {
        uses.individual_subject(t);
        uses.individual(&t.object);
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
                if let NamedOrBlankNode::NamedNode(s) = &t.subject {
                    uses.typed.insert(s);
                }
            }
            Term::NamedNode(n) if *n == rdfs::CLASS => {
                if let NamedOrBlankNode::NamedNode(s) = &t.subject {
                    uses.typed.insert(s);
                }
            }
            Term::NamedNode(n) if *n == rdfs::RESOURCE => {}
            // A property, the ontology or other syntax.
            Term::NamedNode(n)
                if reserved(n.as_str())
                    && !matches!(owl(n.as_str()), "NamedIndividual" | "Thing" | "Nothing") =>
            {
                uses.reject_subject(t);
            }
            _ => uses.individual_subject(t),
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
        "complementOf" => uses.same_kind(subject, &t.object),
        "equivalentClass" => {
            uses.same_kind(subject, &t.object);
            if let Some(object) = node(&t.object) {
                uses.equivalent.entry(subject).or_default().push(object);
                uses.equivalent.entry(object).or_default().push(subject);
            }
        }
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
                && properties.restrictions.contains(b)
            {
                uses.data(&t.object);
            }
        }
        "sameAs" | "differentFrom" => {
            uses.individual_subject(t);
            uses.individual(&t.object);
        }
        "inverseOf" | "equivalentProperty" | "propertyDisjointWith" => {
            uses.reject_subject(t);
            uses.reject(&t.object);
        }
        "propertyChainAxiom" => uses.reject_subject(t),
        "hasValue" | "sourceIndividual" | "targetIndividual" | "argument1" | "argument2" => {
            uses.individual(&t.object);
        }
        "onProperty" | "assertionProperty" | "propertyPredicate" => uses.reject(&t.object),
        _ => {}
    }
}

/// Record the members of the list `t` refers to. `None`: the graph is too repetitive to
/// look at all lists, so that nothing is known.
fn record_list<'a>(
    t: &'a Triple,
    lists: &mut Lists<'_>,
    graph: &'a [Triple],
    different: &HashSet<&NamedOrBlankNode>,
    uses: &mut Uses<'a>,
) -> Option<()> {
    let predicate = owl(t.predicate.as_str());
    let Term::BlankNode(head) = &t.object else {
        // `rdf:nil`, or no list.
        uses.reject_subject(t);
        return Some(());
    };
    let path = match lists.walk(head, graph) {
        Walk::Members(path) => path,
        Walk::Malformed => {
            uses.reject_subject(t);
            return Some(());
        }
        Walk::Exhausted => return None,
    };
    for member in path.into_iter().map(|i| &graph[i].object) {
        match predicate {
            "intersectionOf" | "unionOf" => {
                uses.same_kind(t.subject.as_ref(), member);
                if !uses.class_operand(member) {
                    uses.reject_subject(t);
                }
            }
            "oneOf" => {
                uses.individual(member);
                if matches!(member, Term::Literal(_)) {
                    uses.data.insert(t.subject.as_ref());
                }
                if !uses.individual_operand(member) {
                    uses.reject_subject(t);
                }
            }
            "distinctMembers" => uses.individual(member),
            "members" if different.contains(&t.subject) => uses.individual(member),
            // Properties.
            _ => uses.reject(member),
        }
    }
    Some(())
}

/// The equivalences for which horned-owl refuses the file: those of a name that is declared
/// neither as a class nor as a datatype.
pub(super) fn refused(graph: &[Triple]) -> HashSet<usize> {
    let mut found: HashMap<&NamedNode, Vec<usize>> = HashMap::new();
    for (i, t) in graph.iter().enumerate() {
        if let NamedOrBlankNode::NamedNode(n) = &t.subject
            && equivalence(t)
            && !matches!(owl(n.as_str()), "Thing" | "Nothing")
            && !horned_owl::vocab::is_xsd_datatype(n.as_str())
        {
            found.entry(n).or_default().push(i);
        }
    }
    for t in graph {
        if let (NamedOrBlankNode::NamedNode(n), Term::NamedNode(kind)) = (&t.subject, &t.object)
            && t.predicate == rdf::TYPE
            // What is said about the ontology is read as an annotation.
            && (*kind == rdfs::DATATYPE || matches!(owl(kind.as_str()), "Class" | "Ontology"))
        {
            found.remove(n);
        }
    }
    found.into_values().flatten().collect()
}

/// Type the names that such a triple can only make a class as `owl:Class`.
/// Existing triples keep their index.
pub(super) fn declare(graph: &mut Vec<Triple>, cells: &Cells) -> bool {
    let mut candidates: HashSet<&NamedNode> = graph
        .iter()
        .filter(|t| definition(t) || equivalence(t))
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
        record(t, &properties, &mut uses);
    }
    let typed = |name: &str| -> HashSet<_> {
        graph
            .iter()
            .filter(|t| {
                t.predicate == rdf::TYPE
                    && matches!(&t.object, Term::NamedNode(n) if owl(n.as_str()) == name)
            })
            .map(|t| &t.subject)
            .collect()
    };
    // Members of these are classes, so they say nothing about a candidate.
    let disjoint_classes = typed("AllDisjointClasses");
    let different = typed("AllDifferent");
    let mut lists = Lists::new(cells, graph);
    for t in graph.iter() {
        let known = match owl(t.predicate.as_str()) {
            "intersectionOf" | "unionOf" | "oneOf" | "distinctMembers" | "propertyChainAxiom" => {
                record_list(t, &mut lists, graph, &different, &mut uses)
            }
            "members" if !disjoint_classes.contains(&t.subject) => {
                record_list(t, &mut lists, graph, &different, &mut uses)
            }
            "complementOf" | "equivalentClass" => {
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
    let known = uses.known_classes(graph);
    let accepted: HashSet<NamedNode> = candidates
        .into_iter()
        .filter(|n| uses.is_class(n) && known.contains(&Node::from(*n)))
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
