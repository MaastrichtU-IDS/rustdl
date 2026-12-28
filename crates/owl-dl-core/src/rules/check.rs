//! The rules in a form that can be checked on a model of the ontology without them.
//!
//! An ontology with rules is consistent iff some model of the rest satisfies them, so a model
//! that does is all the proof needed: no engine then has to reason with the rules. The check
//! itself is in the reasoner, which has the models.

use std::collections::HashMap;
use std::sync::Arc;

use super::{
    CE, Clause, Facts, ForIRI, Head, Individual, MutableOntology, Names, RULE_IRI_PREFIX,
    SetOntology, Term, included, is_class,
};
use crate::convert::ANON_IRI_PREFIX;
use crate::ir::{ClassId, IndividualId, RoleId};
use crate::{InternalOntology, OWL_THING_IRI, Vocabulary};

/// A variable (by number) or an individual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckTerm {
    Var(usize),
    Ind(IndividualId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckHead {
    Class(ClassId, CheckTerm),
    Role(RoleId, CheckTerm, CheckTerm),
    Same(CheckTerm, CheckTerm),
    /// The body is a contradiction.
    Never,
}

/// One rule with one head atom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CheckRule {
    pub variables: usize,
    pub classes: Vec<(ClassId, CheckTerm)>,
    pub roles: Vec<(RoleId, CheckTerm, CheckTerm)>,
    pub differ: Vec<(CheckTerm, CheckTerm)>,
    pub head: CheckHead,
}

/// The applied rules of an ontology, and the ontology without them.
#[derive(Clone, Debug)]
pub struct RuleCheck {
    /// The ontology without its rules, plus a name for each class expression of a rule: `Q`
    /// holds wherever the expression does if it is in a body, and implies it if it is in a head.
    pub ontology: Arc<InternalOntology>,
    pub rules: Vec<CheckRule>,
    /// What a variable ranges over.
    pub named: Vec<IndividualId>,
    /// How many axioms the ontology with the lowered rules had when this was made. One that has
    /// another number was changed since, and this does not speak for it.
    pub axioms: usize,
    /// How many classes this ontology and that one have in common: the first ones of both.
    pub classes: u32,
}

/// The clauses to check, with the class expressions replaced by names, before conversion.
pub(crate) struct Unconverted<A: ForIRI> {
    clauses: Vec<Clause<A>>,
    named: Vec<Individual<A>>,
    /// The axioms for the names; empty when every expression is a class.
    definitions: Vec<horned_owl::model::Component<A>>,
    individuals: Vec<Individual<A>>,
}

pub(super) fn unconverted<A: ForIRI>(
    mut clauses: Vec<Clause<A>>,
    facts: &Facts<A>,
    names: &Names<A>,
) -> Unconverted<A> {
    let mut definitions = Vec::new();
    let mut known: HashMap<(bool, CE<A>), CE<A>> = HashMap::new();
    let mut name = |ce: &mut CE<A>, body: bool| {
        if matches!(ce, CE::Class(_)) {
            return;
        }
        let next = known.len();
        let q = known.entry((body, ce.clone())).or_insert_with(|| {
            let q = CE::Class(names.build.class(format!("{RULE_IRI_PREFIX}check:{next}")));
            definitions.push(if body {
                included(ce.clone(), q.clone()).into()
            } else {
                included(q.clone(), ce.clone()).into()
            });
            q
        });
        *ce = q.clone();
    };
    for c in &mut clauses {
        for (ce, _) in &mut c.classes {
            name(ce, true);
        }
        if let Head::Class(ce, _) = &mut c.head {
            name(ce, false);
        }
    }
    Unconverted {
        clauses,
        named: facts.individuals[..facts.named].to_vec(),
        definitions,
        individuals: facts.individuals.clone(),
    }
}

impl<A: ForIRI> Unconverted<A> {
    /// `plain` with the definitions, unless there are none.
    pub(crate) fn defined(&self, plain: &SetOntology<A>) -> Option<SetOntology<A>> {
        (!self.definitions.is_empty()).then(|| {
            let mut out = plain.clone();
            for c in &self.definitions {
                out.insert(c.clone());
            }
            out
        })
    }

    /// `None` if `ontology` lacks a name the rules use.
    pub(crate) fn converted(
        self,
        ontology: Arc<InternalOntology>,
        axioms: usize,
        classes: u32,
    ) -> Option<RuleCheck> {
        let vocabulary = &ontology.vocabulary;
        let individual = |i: &Individual<A>| match i {
            Individual::Named(n) => vocabulary.individual_id(&n.0),
            Individual::Anonymous(a) => {
                vocabulary.individual_id(&format!("{ANON_IRI_PREFIX}{}", a.0.as_ref()))
            }
        };
        let mut rules = Vec::new();
        for c in &self.clauses {
            let mut variables: HashMap<usize, usize> = HashMap::new();
            let mut term = |t: &Term| {
                Some(match t {
                    Term::Var(v) => {
                        let next = variables.len();
                        CheckTerm::Var(*variables.entry(*v).or_insert(next))
                    }
                    Term::Ind(i) => CheckTerm::Ind(individual(&self.individuals[*i])?),
                })
            };
            let class = |ce: &CE<A>, vocabulary: &Vocabulary| match ce {
                CE::Class(c) => vocabulary.class_id(&c.0),
                _ => None,
            };
            let mut out = CheckRule {
                variables: 0,
                classes: Vec::new(),
                roles: Vec::new(),
                differ: Vec::new(),
                head: CheckHead::Never,
            };
            let mut holds = false;
            for (ce, t) in &c.classes {
                let t = term(t)?;
                if is_class(ce, crate::OWL_NOTHING_IRI) {
                    holds = true;
                } else if !is_class(ce, OWL_THING_IRI) {
                    out.classes.push((class(ce, vocabulary)?, t));
                }
            }
            for (p, s, o) in &c.roles {
                out.roles
                    .push((vocabulary.role_id(&p.0)?, term(s)?, term(o)?));
            }
            for (a, b) in &c.differ {
                out.differ.push((term(a)?, term(b)?));
            }
            out.head = match &c.head {
                Head::Class(ce, t) if is_class(ce, OWL_THING_IRI) => {
                    term(t)?;
                    holds = true;
                    CheckHead::Never
                }
                Head::Class(ce, t) if is_class(ce, crate::OWL_NOTHING_IRI) => {
                    term(t)?;
                    CheckHead::Never
                }
                Head::Class(ce, t) => CheckHead::Class(class(ce, vocabulary)?, term(t)?),
                Head::Role(p, s, o) => {
                    CheckHead::Role(vocabulary.role_id(&p.0)?, term(s)?, term(o)?)
                }
                Head::Same(a, b) => CheckHead::Same(term(a)?, term(b)?),
                Head::Never => CheckHead::Never,
            };
            out.variables = variables.len();
            if !holds {
                rules.push(out);
            }
        }
        let named = self.named.iter().map(individual).collect::<Option<_>>()?;
        Some(RuleCheck {
            ontology,
            rules,
            named,
            axioms,
            classes,
        })
    }
}
