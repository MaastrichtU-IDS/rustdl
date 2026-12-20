//! #769: single data-property keys on owl:Thing over asserted string values.
use super::{
    AnnotatedComponent, Axiom, ClassExpression, Component as C, ForIRI, Individual,
    InternalOntology, OWL_THING_IRI, exact_string_literal,
};
use horned_owl::model::PropertyExpression;
use std::collections::{BTreeMap, BTreeSet};

/// On an assertion-only ontology no further property values need be generated.
/// Sharing any one key value forces equality of the named subjects. Other
/// key shapes and ontologies with rules remain on the reported-drop path.
pub(super) fn lower<A: ForIRI>(
    components: &[&AnnotatedComponent<A>],
    out: &mut InternalOntology,
) -> bool {
    if !components
        .iter()
        .any(|a| matches!(a.component, C::HasKey(_)))
        || !super::data_properties_enabled()
    {
        return false;
    }
    let mut properties = BTreeSet::new();
    for ac in components {
        match &ac.component {
            C::HasKey(key) => {
                let ClassExpression::Class(c) = &key.ce else {
                    return false;
                };
                let [PropertyExpression::DataProperty(dp)] = key.vpe.as_slice() else {
                    return false;
                };
                if c.0.as_ref() != OWL_THING_IRI
                    || dp.0.as_ref() == "http://www.w3.org/2002/07/owl#topDataProperty"
                {
                    return false;
                }
                properties.insert(dp.0.as_ref());
            }
            C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::AnnotationAssertion(_)
            | C::DeclareNamedIndividual(_)
            | C::DeclareClass(_)
            | C::DeclareDataProperty(_)
            | C::DeclareObjectProperty(_)
            | C::DeclareAnnotationProperty(_)
            | C::DeclareDatatype(_)
            | C::DataPropertyAssertion(_)
            | C::NegativeDataPropertyAssertion(_)
            | C::SameIndividual(_)
            | C::DifferentIndividuals(_) => {}
            _ => return false,
        }
    }
    let mut groups = BTreeMap::<_, BTreeSet<&str>>::new();
    for ac in components {
        if let C::DataPropertyAssertion(ax) = &ac.component
            && properties.contains(ax.dp.0.as_ref())
        {
            let Individual::Named(subject) = &ax.from else {
                return false;
            };
            let Some(value) = exact_string_literal(&ax.to) else {
                return false;
            };
            groups
                .entry((ax.dp.0.as_ref(), value))
                .or_default()
                .insert(subject.0.as_ref());
        }
    }
    for group in groups.into_values().filter(|g| g.len() > 1) {
        let ids = group
            .into_iter()
            .map(|iri| out.vocabulary.intern_individual(iri))
            .collect();
        out.axioms.push(Axiom::SameIndividual(ids));
    }
    true
}
