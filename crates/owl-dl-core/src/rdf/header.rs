//! horned-owl 7 treats non-type predicates on the ontology subject as
//! annotations, even for declared logical properties (#853).
use horned_owl::model::{
    AnnotatedComponent, AnnotationValue, Class, Component, DataProperty, DataPropertyAssertion,
    DifferentIndividuals, DisjointClasses, IRI, MutableOntology, NamedIndividual, ObjectProperty,
    ObjectPropertyAssertion, RcStr, SameIndividual, SubClassOf,
};
use horned_owl::ontology::set::SetOntology;
use horned_owl::vocab::is_annotation_builtin;
use std::collections::HashMap;

#[derive(Default)]
struct Declarations {
    object: bool,
    data: bool,
    annotation: bool,
}

// Count only unresolved logical candidates. Genuine metadata, including
// undeclared custom annotations, is left exactly as read.
pub(super) fn recover(ontology: &mut SetOntology<RcStr>) -> usize {
    let mut subject = None;
    let mut predicates = HashMap::new();
    let mut annotations = Vec::new();
    for ax in ontology.iter() {
        match &ax.component {
            Component::OntologyID(id) => subject = id.iri.as_ref(),
            Component::OntologyAnnotation(a) => {
                predicates
                    .entry(a.0.ap.0.clone())
                    .or_insert_with(Declarations::default);
                annotations.push((ax, &a.0));
            }
            _ => {}
        }
    }
    if annotations.is_empty() {
        return 0;
    }
    for ax in ontology.iter() {
        match &ax.component {
            Component::DeclareObjectProperty(p) => {
                if let Some(d) = predicates.get_mut(&p.0.0) {
                    d.object = true;
                }
            }
            Component::DeclareDataProperty(p) => {
                if let Some(d) = predicates.get_mut(&p.0.0) {
                    d.data = true;
                }
            }
            Component::DeclareAnnotationProperty(p) => {
                if let Some(d) = predicates.get_mut(&p.0.0) {
                    d.annotation = true;
                }
            }
            _ => {}
        }
    }
    let mut dropped = 0;
    let mut recovered = Vec::new();
    for (ax, a) in annotations {
        let p = &a.ap.0;
        let decl = &predicates[p];
        let name = p.as_ref();
        if !decl.object && !decl.data && !logical_predicate(name) {
            continue;
        }
        // Anonymous headers have no recoverable subject. A conflicting
        // declaration or mismatched value is not evidence for an assertion.
        if let Some(s) = subject
            && !decl.annotation
            && !(decl.object && decl.data)
            && let Some(component) = logical_axiom(s, p, &a.av, decl)
        {
            recovered.push((
                ax.clone(),
                AnnotatedComponent::new(component, a.ann.clone()),
            ));
        } else {
            dropped += 1;
        }
    }
    for (old, new) in recovered {
        ontology.remove(&old);
        ontology.insert(new);
    }
    dropped
}

fn logical_predicate(name: &str) -> bool {
    (name.starts_with("http://www.w3.org/2000/01/rdf-schema#")
        || name.starts_with("http://www.w3.org/2002/07/owl#"))
        && !is_annotation_builtin(name)
        && !matches!(
            name,
            "http://www.w3.org/2002/07/owl#imports" | "http://www.w3.org/2002/07/owl#versionIRI"
        )
}

fn logical_axiom(
    s: &IRI<RcStr>,
    p: &IRI<RcStr>,
    value: &AnnotationValue<RcStr>,
    decl: &Declarations,
) -> Option<Component<RcStr>> {
    let from = NamedIndividual(s.clone()).into();
    if decl.data
        && let AnnotationValue::Literal(to) = value
    {
        return Some(
            DataPropertyAssertion {
                dp: DataProperty(p.clone()),
                from,
                to: to.clone(),
            }
            .into(),
        );
    }
    let AnnotationValue::IRI(target) = value else {
        return None;
    };
    let to = NamedIndividual(target.clone()).into();
    Some(match p.as_ref() {
        "http://www.w3.org/2000/01/rdf-schema#subClassOf" => SubClassOf {
            sub: Class(s.clone()).into(),
            sup: Class(target.clone()).into(),
        }
        .into(),
        "http://www.w3.org/2002/07/owl#disjointWith" => {
            DisjointClasses(vec![Class(s.clone()).into(), Class(target.clone()).into()]).into()
        }
        "http://www.w3.org/2002/07/owl#sameAs" => SameIndividual(vec![from, to]).into(),
        "http://www.w3.org/2002/07/owl#differentFrom" => {
            DifferentIndividuals(vec![from, to]).into()
        }
        _ if decl.object => ObjectPropertyAssertion {
            ope: ObjectProperty(p.clone()).into(),
            from,
            to,
        }
        .into(),
        _ => return None,
    })
}
