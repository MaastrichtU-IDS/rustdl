//! What to ground: the axioms that can matter for the query, in negation
//! normal form. Independent of the domain size.
//!
//! Start from the query class and leave out each axiom that holds whenever all
//! names not needed so far are empty. This is a locality module: emptying the
//! unused names extends any model of the kept axioms to one of the whole
//! ontology, over the same domain. The caller still checks every model against
//! all axioms. Conversely the kept axioms are a subset, so a size without a
//! model of them has no model of the ontology either.
use super::{ALL, BOTTOM, C, CE, EMPTY, Instant, Iri, OP, Ontology, Person, SP, TOP, kind};
use super::{Build, Class, Kinded, ObjectProperty, RcStr, Visit, Walk, search::Stop};
use std::collections::{HashMap, HashSet};

#[derive(Clone, Copy, Debug, Hash, Eq, PartialEq)]
pub(super) enum Kind {
    Class,
    Role,
    Inverse,
    Name,
}
pub(super) type Key = (Kind, Iri);
type On = HashSet<Key>;

/// A condition on one element. Negation occurs at the leaves only.
#[derive(Debug, Hash, Eq, PartialEq)]
pub(super) enum F {
    Const(bool),
    /// In the class, or equal to the individual.
    Is(Key, bool),
    Loop(OP, bool),
    And(Vec<F>),
    Or(Vec<F>),
    /// At least this many successors satisfy the condition.
    AtLeast(usize, OP, Box<F>),
    /// All successors except at most this many satisfy the condition.
    AllBut(usize, OP, Box<F>),
    /// The individual is a successor.
    Value(OP, Iri),
}
pub(super) enum Rule {
    /// Holds at every element.
    Every(F),
    /// At each element, at most one of these fails.
    AllButOne(Vec<F>),
    /// Role inclusion, from one role or a chain of two.
    Role(Vec<OP>, OP),
}
pub(super) struct Plan {
    pub(super) rules: Vec<Rule>,
    /// Must hold at element zero.
    pub(super) query: Vec<F>,
}

fn join(and: bool, parts: impl IntoIterator<Item = F>) -> F {
    let mut kept = vec![];
    for part in parts {
        match part {
            F::Const(value) if value == and => (),
            F::Const(_) => return part,
            F::And(xs) if and => kept.extend(xs),
            F::Or(xs) if !and => kept.extend(xs),
            _ => kept.push(part),
        }
    }
    match kept.len() {
        0 => F::Const(and),
        1 => kept.remove(0),
        _ if and => F::And(kept),
        _ => F::Or(kept),
    }
}
/// False if the role is empty because nothing needs it.
fn live(role: &OP, on: &On) -> bool {
    let (OP::ObjectProperty(r) | OP::InverseObjectProperty(r)) = role;
    match r.0.as_ref() {
        ALL => true,
        EMPTY => false,
        _ => on.contains(&(Kind::Role, r.0.clone())),
    }
}
fn at_least(k: usize, role: &OP, fill: F, on: &On) -> F {
    if k == 0 {
        F::Const(true)
    } else if !live(role, on) || fill == F::Const(false) {
        F::Const(false)
    } else {
        F::AtLeast(k, role.clone(), fill.into())
    }
}
fn all_but(k: usize, role: &OP, fill: F, on: &On) -> F {
    if !live(role, on) || fill == F::Const(true) {
        F::Const(true)
    } else {
        F::AllBut(k, role.clone(), fill.into())
    }
}
fn name(a: &Person) -> Result<Iri, String> {
    match a {
        Person::Named(x) => Ok(x.0.clone()),
        Person::Anonymous(_) => Err("anonymous individual".into()),
    }
}
fn is(a: &Person, yes: bool) -> Result<F, String> {
    Ok(F::Is((Kind::Name, name(a)?), yes))
}
/// `expr` if `yes`, else its complement.
fn lower(expr: &CE, yes: bool, on: &On) -> Result<F, String> {
    Ok(match expr {
        CE::Class(x) => {
            let key = (Kind::Class, x.0.clone());
            match x.0.as_ref() {
                TOP => F::Const(yes),
                BOTTOM => F::Const(!yes),
                _ if on.contains(&key) => F::Is(key, yes),
                _ => F::Const(!yes),
            }
        }
        CE::ObjectComplementOf(x) => lower(x, !yes, on)?,
        CE::ObjectIntersectionOf(xs) | CE::ObjectUnionOf(xs) => {
            let parts: Result<Vec<_>, _> = xs.iter().map(|x| lower(x, yes, on)).collect();
            join(matches!(expr, CE::ObjectIntersectionOf(_)) == yes, parts?)
        }
        CE::ObjectOneOf(xs) => {
            let parts: Result<Vec<_>, _> = xs.iter().map(|x| is(x, yes)).collect();
            join(!yes, parts?)
        }
        CE::ObjectHasSelf(role) if live(role, on) => F::Loop(role.clone(), yes),
        CE::ObjectHasSelf(_) => F::Const(!yes),
        CE::ObjectHasValue { ope, i } if !yes => all_but(0, ope, is(i, false)?, on),
        CE::ObjectHasValue { ope, i } if live(ope, on) => F::Value(ope.clone(), name(i)?),
        CE::ObjectHasValue { .. } => F::Const(false),
        CE::ObjectSomeValuesFrom { ope, bce } if yes => at_least(1, ope, lower(bce, true, on)?, on),
        CE::ObjectSomeValuesFrom { ope, bce } => all_but(0, ope, lower(bce, false, on)?, on),
        CE::ObjectAllValuesFrom { ope, bce } if yes => all_but(0, ope, lower(bce, true, on)?, on),
        CE::ObjectAllValuesFrom { ope, bce } => at_least(1, ope, lower(bce, false, on)?, on),
        CE::ObjectMinCardinality { n, ope, bce }
        | CE::ObjectMaxCardinality { n, ope, bce }
        | CE::ObjectExactCardinality { n, ope, bce } => {
            let k = *n as usize;
            let least = |k| Ok::<_, String>(at_least(k, ope, lower(bce, true, on)?, on));
            let most = |k| Ok::<_, String>(all_but(k, ope, lower(bce, false, on)?, on));
            let below = || k.checked_sub(1).map_or(Ok(F::Const(false)), most);
            match (expr, yes) {
                (CE::ObjectMinCardinality { .. }, true) => least(k)?,
                (CE::ObjectMinCardinality { .. }, false) => below()?,
                (CE::ObjectMaxCardinality { .. }, true) => most(k)?,
                (CE::ObjectMaxCardinality { .. }, false) => least(k + 1)?,
                (_, true) => join(true, [least(k)?, most(k)?]),
                (_, false) => join(false, [least(k + 1)?, below()?]),
            }
        }
        _ => return Err(format!("class expression {expr:?}")),
    })
}
fn inverse(role: &OP) -> OP {
    match role {
        OP::ObjectProperty(r) => OP::InverseObjectProperty(r.clone()),
        OP::InverseObjectProperty(r) => OP::ObjectProperty(r.clone()),
    }
}

/// At most one part fails.
fn different(mut parts: Vec<F>) -> Vec<Rule> {
    parts.retain(|f| *f != F::Const(true));
    match parts.len() {
        0 | 1 => vec![],
        2 => vec![Rule::Every(join(false, parts))],
        _ => vec![Rule::AllButOne(parts)],
    }
}

/// The axiom, given that every name outside `on` is empty. No rules are left
/// if it then holds in every interpretation.
fn rules(component: &C, on: &On) -> Result<Vec<Rule>, String> {
    let implies = |a: &CE, b: &CE| {
        let parts = [lower(a, false, on)?, lower(b, true, on)?];
        Ok::<_, String>(Rule::Every(join(false, parts)))
    };
    let role = |r: &OP, s: &OP| Rule::Role(vec![r.clone()], s.clone());
    let mut rules = match component {
        C::OntologyID(_)
        | C::DocIRI(_)
        | C::OntologyAnnotation(_)
        | C::DeclareAnnotationProperty(_)
        | C::AnnotationAssertion(_)
        | C::SubAnnotationPropertyOf(_)
        | C::AnnotationPropertyDomain(_)
        | C::AnnotationPropertyRange(_)
        | C::DeclareClass(_)
        | C::DeclareObjectProperty(_)
        | C::DeclareNamedIndividual(_) => vec![],
        C::SubClassOf(x) => vec![implies(&x.sub, &x.sup)?],
        // A cycle of inclusions.
        C::EquivalentClasses(x) => (x.0.iter())
            .zip(x.0.iter().cycle().skip(1))
            .map(|(a, b)| implies(a, b))
            .collect::<Result<_, _>>()?,
        C::DisjointClasses(x) => {
            let parts: Result<Vec<_>, _> = x.0.iter().map(|x| lower(x, false, on)).collect();
            different(parts?)
        }
        // Each individual is exactly one element, so one direction is enough.
        C::SameIndividual(x) => (x.0.windows(2))
            .map(|v| {
                Ok(Rule::Every(join(
                    false,
                    [is(&v[0], false)?, is(&v[1], true)?],
                )))
            })
            .collect::<Result<_, String>>()?,
        C::DifferentIndividuals(x) => {
            let parts: Result<Vec<_>, _> = x.0.iter().map(|a| is(a, false)).collect();
            different(parts?)
        }
        C::ClassAssertion(x) => {
            let parts = [is(&x.i, false)?, lower(&x.ce, true, on)?];
            vec![Rule::Every(join(false, parts))]
        }
        C::ObjectPropertyAssertion(x) => {
            let edge = if live(&x.ope, on) {
                F::Value(x.ope.clone(), name(&x.to)?)
            } else {
                F::Const(false)
            };
            vec![Rule::Every(join(false, [is(&x.from, false)?, edge]))]
        }
        C::NegativeObjectPropertyAssertion(x) => {
            let edge = all_but(0, &x.ope, is(&x.to, false)?, on);
            vec![Rule::Every(join(false, [is(&x.from, false)?, edge]))]
        }
        C::ObjectPropertyDomain(x) => {
            let none = all_but(0, &x.ope, F::Const(false), on);
            vec![Rule::Every(join(false, [none, lower(&x.ce, true, on)?]))]
        }
        C::ObjectPropertyRange(x) => {
            vec![Rule::Every(all_but(0, &x.ope, lower(&x.ce, true, on)?, on))]
        }
        C::IrreflexiveObjectProperty(x) => {
            vec![Rule::Every(lower(
                &CE::ObjectHasSelf(x.0.clone()),
                false,
                on,
            )?)]
        }
        C::SymmetricObjectProperty(x) => vec![role(&x.0, &inverse(&x.0))],
        C::TransitiveObjectProperty(x) => {
            vec![Rule::Role(vec![x.0.clone(), x.0.clone()], x.0.clone())]
        }
        C::InverseObjectProperties(x) => {
            let (r, s) = (
                OP::ObjectProperty(x.0.clone()),
                OP::ObjectProperty(x.1.clone()),
            );
            vec![role(&r, &inverse(&s)), role(&s, &inverse(&r))]
        }
        C::EquivalentObjectProperties(x) if x.0.len() == 2 => {
            vec![role(&x.0[0], &x.0[1]), role(&x.0[1], &x.0[0])]
        }
        C::SubObjectPropertyOf(x) => match &x.sub {
            SP::ObjectPropertyExpression(r) => vec![role(r, &x.sup)],
            SP::ObjectPropertyChain(parts) if parts.len() == 2 => {
                vec![Rule::Role(parts.clone(), x.sup.clone())]
            }
            SP::ObjectPropertyChain(_) => return Err("expected two properties in chain".into()),
        },
        _ => return Err(kind(component)),
    };
    rules.retain(|rule| match rule {
        Rule::Every(f) => *f != F::Const(true),
        Rule::Role(from, _) => from.iter().all(|r| live(r, on)),
        Rule::AllButOne(_) => true,
    });
    Ok(rules)
}

#[derive(Default)]
struct Names(Vec<Key>);
impl Visit<RcStr> for Names {
    fn visit_class(&mut self, class: &Class<RcStr>) {
        self.0.push((Kind::Class, class.0.clone()));
    }
    fn visit_object_property(&mut self, property: &ObjectProperty<RcStr>) {
        self.0.push((Kind::Role, property.0.clone()));
    }
}

pub(super) fn plan(onto: &Ontology, query: &[String], end: Instant) -> Result<Plan, Stop> {
    let build = Build::new_rc();
    let query: Vec<Iri> = query.iter().map(|x| build.iri(x.as_str())).collect();
    let mut on: On = (query.iter().take(1))
        .map(|x| (Kind::Class, x.clone()))
        .collect();
    let mut axioms: Vec<_> = onto.iter().collect();
    // Set order is random. Grouping by kind helps the solver, which tends to
    // decide variables in order of creation. A full sort takes seconds.
    axioms.sort_by_key(|axiom| axiom.component.kind());
    let mut kept = vec![false; axioms.len()];
    // Axioms left out so far, by the names they use.
    let mut waiting: HashMap<Key, Vec<usize>> = HashMap::new();
    for i in 0..axioms.len() {
        let mut queue = vec![(i, true)];
        while let Some((i, first)) = queue.pop() {
            if Instant::now() >= end {
                return Err(Stop::Limit);
            }
            if kept[i] {
                continue;
            }
            let found = rules(&axioms[i].component, &on).map_err(Stop::Unsupported)?;
            kept[i] = !found.is_empty();
            let mut names = Walk::new(Names::default());
            names.annotated_component(axioms[i]);
            for key in names.into_visit().0 {
                if !kept[i] && first {
                    waiting.entry(key).or_default().push(i);
                } else if kept[i] && on.insert(key.clone()) {
                    // They may matter now.
                    let users = waiting.remove(&key).into_iter().flatten();
                    queue.extend(users.map(|i| (i, false)));
                }
            }
        }
    }
    let mut plan = Plan {
        rules: vec![],
        query: vec![],
    };
    for (axiom, _) in axioms.iter().zip(kept).filter(|(_, kept)| *kept) {
        let rules = rules(&axiom.component, &on).map_err(Stop::Unsupported)?;
        plan.rules.extend(rules);
    }
    for (i, iri) in query.iter().enumerate() {
        let class = CE::Class(Class(iri.clone()));
        plan.query
            .push(lower(&class, i == 0, &on).map_err(Stop::Unsupported)?);
    }
    Ok(plan)
}
