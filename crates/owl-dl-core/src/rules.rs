//! SWRL (DL-safe) rules: rewritten into ordinary axioms before conversion.
//!
//! A rule `B1, …, Bn → H1, …, Hm` holds when every assignment of its variables to NAMED
//! individuals that satisfies the body satisfies the head. [`lower`] replaces the rules of an
//! ontology by class axioms and assertions that say the same (a conservative extension over
//! fresh names under [`RULE_IRI_PREFIX`]), so no engine and no gate has to know about rules.
//! The design, with the proofs, is `docs/superpowers/specs/2026-12-27-swrl-rules-design.md`.
//!
//! In short: a marker class `N` holds for every named individual, the body is folded from its
//! leaves into the head's subject through axioms `C1 ⊓ … ⊑ M` and `∃r.M ⊑ M'`, and only the
//! variables a tree cannot express are replaced by each named individual in turn.
//!
//! A rule is applied whole or dropped whole, with the reason.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use horned_owl::model::{
    AnnotatedComponent, Atom, Build, Class, ClassAssertion, ClassExpression as CE, Component as C,
    DArgument, DataProperty, DataRange, DeclareClass, DeclareDataProperty, DeclareNamedIndividual,
    DeclareObjectProperty, ForIRI, IArgument, IRI, Individual, MutableOntology, NamedIndividual,
    ObjectProperty, ObjectPropertyAssertion, ObjectPropertyExpression as OPE, Rule, SameIndividual,
    SubClassOf,
};
use horned_owl::ontology::set::SetOntology;
use horned_owl::visitor::immutable::{Visit, Walk};

mod reach;
pub use reach::{KeepAllInstances, keep_all_instances};

use crate::top_bottom_roles::{OWL_BOTTOM_OBJECT_PROPERTY, OWL_TOP_OBJECT_PROPERTY};
use crate::{ConceptPool, ConversionError, OWL_NOTHING_IRI, OWL_THING_IRI, Vocabulary};

/// The prefix of every class and property the lowering introduces. Reserved, like
/// [`crate::DKEY_IRI_PREFIX`]: such names never appear in an answer.
pub const RULE_IRI_PREFIX: &str = "urn:rustdl-rule:";

/// Whether `iri` names a class or property of the lowering.
#[must_use]
pub fn is_rule_iri(iri: &str) -> bool {
    iri.starts_with(RULE_IRI_PREFIX)
}

/// The marker class that every named individual has.
pub(crate) fn named_class_iri() -> String {
    format!("{RULE_IRI_PREFIX}named")
}

/// Whether `iri` names a class conversion made up (a data key, or a class of the rule
/// lowering), which no answer may show.
#[must_use]
pub fn is_hidden_class_iri(iri: &str) -> bool {
    is_rule_iri(iri) || crate::is_dkey_iri(iri)
}

/// The most axioms the rules of one ontology may become. Rules beyond it are dropped,
/// largest first, and reported.
pub const DEFAULT_GROUNDING_MAX: usize = 100_000;

/// `RUSTDL_RULE_GROUNDING_MAX`, or [`DEFAULT_GROUNDING_MAX`]. `0` drops every rule that says
/// something.
#[must_use]
pub fn grounding_max() -> usize {
    std::env::var("RUSTDL_RULE_GROUNDING_MAX")
        .ok()
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(DEFAULT_GROUNDING_MAX)
}

/// How many choices of grounded variables [`plan`] tries before it gives a rule up.
const PLAN_LIMIT: usize = 100_000;

/// What conversion did with the rules of an ontology.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RuleSummary {
    /// Rules in the source.
    pub total: usize,
    /// Rules lowered to axioms.
    pub applied: usize,
    /// Rules proved to say nothing here, so that no axiom stands for them.
    pub inert: usize,
}

/// The result of [`lower`].
pub struct Lowered<A: ForIRI> {
    /// The source without its rules, plus the axioms that stand for them.
    pub ontology: SetOntology<A>,
    /// The source without its rules, or with a few of their instances, when that has the same
    /// class subsumptions as the source provided the source is consistent, and some rule was
    /// applied.
    pub beside: Option<SetOntology<A>>,
    /// Classes whose own superclasses may differ in `beside`.
    pub beside_except: Vec<Class<A>>,
    /// Each axiom that stands for (a step of) one rule, with that rule. The assertions shared by
    /// all rules (`N(a)`, `L(a, h)`) have no entry.
    pub origins: Vec<(C<A>, AnnotatedComponent<A>)>,
    /// The reason for each dropped rule.
    pub dropped: Vec<String>,
    pub summary: RuleSummary,
}

/// A rule's term: a variable or an individual, both by index.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Term {
    Var(usize),
    Ind(usize),
}

/// One head atom, or none (a contradiction).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Head<A: ForIRI> {
    Class(CE<A>, Term),
    Role(ObjectProperty<A>, Term, Term),
    Same(Term, Term),
    Never,
}

/// A rule with at most one head atom and no `sameAs` in its body.
#[derive(Clone, Debug)]
struct Clause<A: ForIRI> {
    /// The number of the source rule.
    rule: usize,
    classes: Vec<(CE<A>, Term)>,
    roles: Vec<(ObjectProperty<A>, Term, Term)>,
    differ: Vec<(Term, Term)>,
    head: Head<A>,
    /// Whether the source rule has a variable (it may have lost all its atoms).
    has_variable: bool,
}

/// What is known about the ontology around the rules.
#[allow(clippy::struct_excessive_bools)] // independent facts
struct Facts<A: ForIRI> {
    /// Every individual, the named ones first.
    individuals: Vec<Individual<A>>,
    named: usize,
    index: HashMap<Individual<A>, usize>,
    declared: HashSet<IRI<A>>,
    /// A nominal outside class assertions, rules and `listings`.
    nominal_in_tbox: bool,
    /// The axioms `C ≡ {a, …}` that say no more than `C(a), …` (see [`listings`]).
    listings: HashSet<C<A>>,
    listed_classes: Vec<Class<A>>,
    /// The individuals they list.
    listed: BTreeSet<usize>,
    nominal: bool,
    universal_role: bool,
    /// A positive object property assertion, or a key.
    connected: bool,
}

struct Scan<A: ForIRI> {
    named: BTreeSet<Individual<A>>,
    anonymous: BTreeSet<Individual<A>>,
    nominal: bool,
    universal_role: bool,
}

impl<A: ForIRI> Default for Scan<A> {
    fn default() -> Self {
        Self {
            named: BTreeSet::new(),
            anonymous: BTreeSet::new(),
            nominal: false,
            universal_role: false,
        }
    }
}

impl<A: ForIRI> Visit<A> for Scan<A> {
    fn visit_named_individual(&mut self, i: &NamedIndividual<A>) {
        self.named.insert(Individual::Named(i.clone()));
    }
    fn visit_individual(&mut self, i: &Individual<A>) {
        match i {
            Individual::Named(_) => self.named.insert(i.clone()),
            Individual::Anonymous(_) => self.anonymous.insert(i.clone()),
        };
    }
    fn visit_class_expression(&mut self, ce: &CE<A>) {
        self.nominal |= matches!(ce, CE::ObjectOneOf(_) | CE::ObjectHasValue { .. });
    }
    fn visit_object_property(&mut self, p: &ObjectProperty<A>) {
        self.universal_role |= p.0.as_ref() == OWL_TOP_OBJECT_PROPERTY;
    }
}

fn is_annotation<A: ForIRI>(c: &C<A>) -> bool {
    matches!(
        c,
        C::OntologyID(_)
            | C::DocIRI(_)
            | C::OntologyAnnotation(_)
            | C::AnnotationAssertion(_)
            | C::SubAnnotationPropertyOf(_)
            | C::AnnotationPropertyDomain(_)
            | C::AnnotationPropertyRange(_)
    )
}

/// The class that stands for the expression of a query starts with this.
pub const QUERY_IRI_PREFIX: &str = "urn:rustdl-ce-probe";

/// The class that stands for the superclass of a subsumption query.
pub const QUERY_SUPERCLASS_IRI: &str = "urn:rustdl-ce-probe:q2";

/// Whether `c` is the axiom that adds the expression of a query to the ontology.
fn is_query<A: ForIRI>(c: &C<A>) -> bool {
    let query = |ce: &CE<A>| matches!(ce, CE::Class(c) if c.0.starts_with(QUERY_IRI_PREFIX));
    match c {
        C::EquivalentClasses(e) => e.0.iter().any(query),
        C::SubClassOf(a) => query(&a.sub) || query(&a.sup),
        _ => false,
    }
}

fn is_universal<A: ForIRI>(ope: &OPE<A>) -> bool {
    let (OPE::ObjectProperty(p) | OPE::InverseObjectProperty(p)) = ope;
    p.0.as_ref() == OWL_TOP_OBJECT_PROPERTY
}

/// `C ≡ {a, …}` as `(C, {a, …})`.
fn as_listing<A: ForIRI>(c: &C<A>) -> Option<(&Class<A>, &Vec<Individual<A>>)> {
    match c {
        C::EquivalentClasses(e) => match e.0.as_slice() {
            [CE::Class(c), CE::ObjectOneOf(is)] | [CE::ObjectOneOf(is), CE::Class(c)] => {
                Some((c, is))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The axioms `C ≡ {a, …}` whose class occurs nowhere else but in a declaration, in an
/// assertion `C(a)` of a listed individual, and as the whole left side of a `SubClassOf`.
///
/// Such an axiom can be read as the assertions `C(a), …`: in a model of those, make `C` the
/// set of the listed individuals. Every other axiom with `C` holds of a smaller `C` too.
fn listings<A: ForIRI>(src: &SetOntology<A>) -> HashMap<Class<A>, HashSet<Individual<A>>> {
    struct Uses<'a, A: ForIRI>(&'a mut HashMap<Class<A>, HashSet<Individual<A>>>);
    impl<A: ForIRI> Visit<A> for Uses<'_, A> {
        fn visit_class(&mut self, c: &Class<A>) {
            self.0.remove(c);
        }
    }
    let mut found: HashMap<Class<A>, HashSet<Individual<A>>> = HashMap::new();
    let mut twice = HashSet::new();
    for (c, is) in src.iter().filter_map(|ac| as_listing(&ac.component)) {
        if found
            .insert(c.clone(), is.iter().cloned().collect())
            .is_some()
        {
            twice.insert(c.clone());
        }
    }
    found.retain(|c, _| !twice.contains(c));
    if found.is_empty() {
        return found;
    }
    for ac in src {
        let harmless = match &ac.component {
            C::DeclareClass(_) => true,
            C::ClassAssertion(a) => match &a.ce {
                CE::Class(c) => found.get(c).is_none_or(|is| is.contains(&a.i)),
                _ => false,
            },
            // The superclass of a query is asked for its complement: a smaller `C` helps.
            C::EquivalentClasses(e)
                if matches!(e.0.as_slice(),
                [CE::Class(q), CE::Class(_)] if q.0.as_ref() == QUERY_SUPERCLASS_IRI) =>
            {
                true
            }
            c => as_listing(c).is_some(),
        };
        if harmless {
            continue;
        }
        let mut uses = Walk::new(Uses(&mut found));
        match &ac.component {
            C::SubClassOf(a) if matches!(a.sub, CE::Class(_)) => uses.class_expression(&a.sup),
            c => uses.component(c),
        }
    }
    found
}

fn scan<A: ForIRI>(src: &SetOntology<A>) -> Facts<A> {
    let classes = listings(src);
    let mut listings = HashSet::new();
    let mut walk = Walk::new(Scan::default());
    let mut asked = Walk::new(Scan::default());
    let mut declared = HashSet::new();
    let (mut nominal, mut nominal_in_tbox, mut connected) = (false, false, false);
    for ac in src {
        // An annotation names no individual of the domain, and `p ⊑ ⊤` says nothing.
        if is_annotation(&ac.component)
            || matches!(&ac.component, C::SubObjectPropertyOf(a) if is_universal(&a.sup))
        {
            continue;
        }
        if is_query(&ac.component) {
            asked.component(&ac.component);
            continue;
        }
        walk.component(&ac.component);
        match &ac.component {
            C::DeclareClass(d) => drop(declared.insert(d.0.0.clone())),
            C::DeclareObjectProperty(d) => drop(declared.insert(d.0.0.clone())),
            C::DeclareDataProperty(d) => drop(declared.insert(d.0.0.clone())),
            C::DeclareNamedIndividual(d) => drop(declared.insert(d.0.0.clone())),
            C::ObjectPropertyAssertion(_) | C::HasKey(_) => connected = true,
            _ => {}
        }
        let seen = walk.as_mut_visit();
        if std::mem::take(&mut seen.nominal) {
            nominal = true;
            if as_listing(&ac.component).is_some_and(|(c, _)| classes.contains_key(c)) {
                listings.insert(ac.component.clone());
            } else {
                nominal_in_tbox |= !matches!(ac.component, C::ClassAssertion(_) | C::Rule(_));
            }
        }
    }
    let seen = walk.into_visit();
    let asked = asked.into_visit();
    nominal |= asked.nominal;
    nominal_in_tbox |= asked.nominal;
    let named = seen.named.len();
    // A name that only the query has is no value of a rule's variables.
    let mut others = seen.anonymous;
    others.extend(asked.anonymous);
    others.extend(asked.named.into_iter().filter(|i| !seen.named.contains(i)));
    let individuals: Vec<_> = seen.named.into_iter().chain(others).collect();
    let index: HashMap<_, _> = individuals
        .iter()
        .enumerate()
        .map(|(i, x)| (x.clone(), i))
        .collect();
    let listed = classes.values().flatten().map(|i| index[i]).collect();
    Facts {
        individuals,
        named,
        index,
        declared,
        listings,
        listed_classes: classes.into_keys().collect(),
        listed,
        nominal_in_tbox,
        nominal,
        universal_role: seen.universal_role || asked.universal_role,
        connected,
    }
}

/// Rewrite the rules of `src` into ordinary axioms. `None` when it has none.
#[must_use]
pub fn lower<A: ForIRI>(src: &SetOntology<A>) -> Option<Lowered<A>> {
    let mut rules: Vec<(&AnnotatedComponent<A>, &Rule<A>)> = src
        .iter()
        .filter_map(|ac| match &ac.component {
            C::Rule(r) => Some((ac, r)),
            _ => None,
        })
        .collect();
    if rules.is_empty() {
        return None;
    }
    rules.sort_unstable();
    // The same rule under two annotations is one rule.
    rules.dedup_by(|a, b| a.1 == b.1);

    let facts = scan(src);
    let mut plain = SetOntology::new();
    for ac in src {
        if !matches!(ac.component, C::Rule(_)) {
            plain.insert(ac.clone());
        }
    }
    let names = Names::new();
    // A rule's names stay in the signature whatever becomes of the rule.
    for (_, rule) in &rules {
        declare_names(rule, &facts, &mut plain);
    }

    let mut dropped = Vec::new();
    let mut read: Vec<Vec<Clause<A>>> = Vec::new();
    for (i, (_, rule)) in rules.iter().enumerate() {
        read.push(match clauses(i, rule, &facts, &names) {
            Ok(cs) => cs,
            Err(reason) => {
                dropped.push(reason);
                Vec::new()
            }
        });
    }
    let mut clauses: Vec<Clause<A>> = read.into_iter().flatten().collect();
    if facts.named == 0 {
        clauses.retain(|c| !c.has_variable);
    }
    // Rules that can only relate individuals nothing connects: identify their variables.
    if !facts.nominal
        && !facts.universal_role
        && !facts.connected
        && clauses.iter().all(is_connected)
    {
        for c in &mut clauses {
            collapse(c);
        }
        clauses.retain(|c| !is_vacuous(c));
    }

    // Only the instances that some individuals can meet, where that is known.
    let reach = reach::reach(&plain, &clauses, &facts);
    if let Some(reach) = &reach {
        clauses.retain(|c| reach.bindings(c, &[]).is_none_or(|b| !b.is_empty()));
    }

    let mut plans: Vec<(usize, Clause<A>, Plan)> = Vec::new();
    let mut lost: BTreeMap<usize, &str> = BTreeMap::new();
    for c in clauses {
        match plan(&c, &facts, &names) {
            Some(mut p) => {
                p.bindings = reach.as_ref().and_then(|r| r.bindings(&c, &p.ground));
                if let Some(b) = &p.bindings {
                    p.axioms = p.per_instance.saturating_mul(b.len());
                }
                plans.push((p.axioms, c, p));
            }
            None => drop(lost.insert(c.rule, "SWRL rule with too many variables")),
        }
    }
    // The budget admits whole rules, the smallest first.
    let mut cost: BTreeMap<usize, usize> = BTreeMap::new();
    for (n, c, _) in &plans {
        let sum = cost.entry(c.rule).or_default();
        *sum = sum.saturating_add(*n);
    }
    let mut order: Vec<(usize, usize)> = cost.into_iter().map(|(r, n)| (n, r)).collect();
    order.sort_unstable();
    let (mut left, mut applied) = (grounding_max(), BTreeSet::new());
    for (n, r) in order {
        if lost.contains_key(&r) {
            continue;
        }
        if n > left {
            lost.insert(r, "SWRL grounding budget");
        } else {
            left -= n;
            applied.insert(r);
        }
    }
    let mut out = Emit::new(&facts, &names);
    plans.retain(|(_, c, _)| applied.contains(&c.rule));
    for (_, c, p) in &plans {
        out.ground(c, p);
    }
    // Never half a rule.
    for &r in &out.unwritten {
        applied.remove(&r);
        lost.insert(r, "SWRL rule with an instance of no tree form");
    }
    out.axioms.retain(|(_, r)| applied.contains(r));
    plans.retain(|(_, c, _)| applied.contains(&c.rule));
    dropped.extend(lost.values().map(|why| format!("Rule: {why}")));
    let ontology = with_axioms(&plain, &out);
    // Without rules, or, where `C ⊑ D` with `C ≡ {a, …}` can depend on the types that rules
    // give `a, …`, with their instances near `a, …`.
    let (mut beside, mut beside_except) = (None, Vec::new());
    if !applied.is_empty() && !facts.nominal_in_tbox && !facts.universal_role {
        let apart = facts.listed.is_empty()
            || reach.is_some_and(|r| r.apart(&facts.listed, plans.iter().map(|(_, c, _)| c)));
        let near = if apart {
            None
        } else {
            near_listed(&plain, &facts, &names, &plans)
        };
        if !apart && near.is_none() {
            beside_except.clone_from(&facts.listed_classes);
        }
        beside = near.or(Some(plain));
    }
    let summary = RuleSummary {
        total: rules.len(),
        applied: applied.len(),
        inert: rules.len() - applied.len() - dropped.len(),
    };
    let origins = out
        .axioms
        .into_iter()
        .map(|(c, rule)| (c, rules[rule].0.clone()))
        .collect();
    Some(Lowered {
        ontology,
        beside,
        beside_except,
        origins,
        dropped,
        summary,
    })
}

/// `plain` with the axioms of `out` and the assertions they share.
fn with_axioms<A: ForIRI>(plain: &SetOntology<A>, out: &Emit<'_, A>) -> SetOntology<A> {
    let (facts, names) = (out.facts, out.names);
    let mut ontology = plain.clone();
    for (component, _) in &out.axioms {
        ontology.insert(component.clone());
    }
    if out.uses_named {
        for a in &facts.individuals[..facts.named] {
            ontology.insert(ClassAssertion::new(
                CE::Class(names.named.clone()),
                a.clone(),
            ));
        }
    }
    if out.uses_link {
        for a in &facts.individuals {
            ontology.insert(ObjectPropertyAssertion::new(
                OPE::ObjectProperty(names.link.clone()),
                a.clone(),
                facts.individuals[0].clone(),
            ));
        }
    }
    ontology
}

/// `plain` with the rule instances over the individuals that assertions connect to a listed
/// one. If the ontology with its rules is consistent, this has the same class subsumptions:
/// interpret those individuals in a counter-model of it, and all others in another model, that
/// of the whole. Rules whose atoms connect all their terms hold across the two parts.
///
/// `None` where that fails (a key, a constant or a nominal in a rule, a rule in two parts) and
/// where it saves too little.
fn near_listed<A: ForIRI>(
    plain: &SetOntology<A>,
    facts: &Facts<A>,
    names: &Names<A>,
    plans: &[(usize, Clause<A>, Plan)],
) -> Option<SetOntology<A>> {
    let nominal = |ce: &CE<A>| {
        let mut walk = Walk::new(Scan::default());
        walk.class_expression(ce);
        walk.into_visit().nominal
    };
    for (_, c, _) in plans {
        let head = matches!(&c.head, Head::Class(ce, _) if nominal(ce));
        if head || !is_connected(c) || c.classes.iter().any(|(ce, _)| nominal(ce)) {
            return None;
        }
    }
    let mut joined = reach::Union((0..facts.individuals.len()).collect());
    for ac in plain {
        match &ac.component {
            C::HasKey(_) => return None,
            C::ObjectPropertyAssertion(a) => {
                joined.join(facts.index[&a.from], facts.index[&a.to]);
            }
            C::SameIndividual(a) => {
                for i in &a.0 {
                    joined.join(facts.index[&a.0[0]], facts.index[i]);
                }
            }
            C::ClassAssertion(a) => {
                let mut walk = Walk::new(Scan::default());
                walk.class_expression(&a.ce);
                let seen = walk.into_visit();
                for i in seen.named.iter().chain(&seen.anonymous) {
                    joined.join(facts.index[&a.i], facts.index[i]);
                }
            }
            _ => {}
        }
    }
    let mut parts: BTreeMap<usize, Vec<usize>> = facts
        .listed
        .iter()
        .map(|&i| (joined.find(i), Vec::new()))
        .collect();
    for i in 0..facts.named {
        if let Some(part) = parts.get_mut(&joined.find(i)) {
            part.push(i);
        }
    }
    if 2 * parts.values().map(Vec::len).sum::<usize>() > facts.named {
        return None;
    }
    let mut left = grounding_max();
    let mut out = Emit::new(facts, names);
    for (_, c, p) in plans {
        let mut bindings = BTreeSet::new();
        for part in parts.values() {
            let mut some: Vec<Vec<usize>> = vec![Vec::new()];
            for _ in &p.ground {
                left = left.checked_sub(some.len().saturating_mul(part.len()))?;
                some = some
                    .iter()
                    .flat_map(|v| part.iter().map(|&i| [v.as_slice(), &[i]].concat()))
                    .collect();
            }
            bindings.extend(some);
        }
        if let Some(needed) = &p.bindings {
            bindings.retain(|b| needed.contains(b));
        }
        let p = Plan {
            bindings: Some(bindings),
            ..p.clone()
        };
        out.ground(c, &p);
    }
    out.unwritten.is_empty().then(|| with_axioms(plain, &out))
}

/// The IRIs a rule names: its classes, properties and individuals.
#[must_use]
pub fn rule_entities<A: ForIRI>(rule: &Rule<A>) -> BTreeSet<String> {
    #[derive(Default)]
    struct Entities(BTreeSet<String>);
    impl<A: ForIRI> Visit<A> for Entities {
        fn visit_class(&mut self, c: &Class<A>) {
            self.0.insert(c.0.to_string());
        }
        fn visit_object_property(&mut self, p: &ObjectProperty<A>) {
            self.0.insert(p.0.to_string());
        }
        fn visit_data_property(&mut self, p: &DataProperty<A>) {
            self.0.insert(p.0.to_string());
        }
        fn visit_named_individual(&mut self, i: &NamedIndividual<A>) {
            self.0.insert(i.0.to_string());
        }
    }
    let mut walk = Walk::new(Entities::default());
    walk.rule(rule);
    walk.into_visit().0
}

/// Whether `c` names an individual, and so adds it to what the variables of a rule range over.
#[must_use]
pub fn names_individual<A: ForIRI>(c: &C<A>) -> bool {
    let mut walk = Walk::new(Scan::default());
    walk.component(c);
    !is_annotation(c) && !walk.into_visit().named.is_empty()
}

struct Declare<'a, A: ForIRI> {
    facts: &'a Facts<A>,
    out: Vec<C<A>>,
}

impl<A: ForIRI> Visit<A> for Declare<'_, A> {
    fn visit_class(&mut self, c: &Class<A>) {
        if !self.facts.declared.contains(&c.0) {
            self.out.push(DeclareClass(c.clone()).into());
        }
    }
    fn visit_object_property(&mut self, p: &ObjectProperty<A>) {
        if !self.facts.declared.contains(&p.0) {
            self.out.push(DeclareObjectProperty(p.clone()).into());
        }
    }
    fn visit_data_property(&mut self, p: &DataProperty<A>) {
        if !self.facts.declared.contains(&p.0) {
            self.out.push(DeclareDataProperty(p.clone()).into());
        }
    }
    fn visit_named_individual(&mut self, i: &NamedIndividual<A>) {
        if !self.facts.declared.contains(&i.0) {
            self.out.push(DeclareNamedIndividual(i.clone()).into());
        }
    }
}

fn declare_names<A: ForIRI>(rule: &Rule<A>, facts: &Facts<A>, out: &mut SetOntology<A>) {
    let mut walk = Walk::new(Declare {
        facts,
        out: Vec::new(),
    });
    walk.rule(rule);
    for c in walk.into_visit().out {
        out.insert(c);
    }
}

/// The fresh names, and the constants the lowering writes.
struct Names<A: ForIRI> {
    build: Build<A>,
    named: Class<A>,
    link: ObjectProperty<A>,
}

impl<A: ForIRI> Names<A> {
    fn new() -> Self {
        let build = Build::new();
        Self {
            named: build.class(named_class_iri()),
            link: build.object_property(format!("{RULE_IRI_PREFIX}link")),
            build,
        }
    }
    fn thing(&self) -> CE<A> {
        CE::Class(self.build.class(OWL_THING_IRI))
    }
    fn nothing(&self) -> CE<A> {
        CE::Class(self.build.class(OWL_NOTHING_IRI))
    }
}

fn is_class<A: ForIRI>(ce: &CE<A>, iri: &str) -> bool {
    matches!(ce, CE::Class(c) if c.0.as_ref() == iri)
}

/// Read `rule` as one clause per head atom. Clauses that hold in every interpretation are left
/// out. `Err` is the reason the rule cannot be applied exactly.
fn clauses<A: ForIRI>(
    number: usize,
    rule: &Rule<A>,
    facts: &Facts<A>,
    names: &Names<A>,
) -> Result<Vec<Clause<A>>, String> {
    let mut reader = Reader {
        facts,
        variables: HashMap::new(),
        vocab: Vocabulary::new(),
        pool: ConceptPool::new(),
        data: data_variables(rule)?,
    };
    let mut body = Clause {
        rule: number,
        classes: Vec::new(),
        roles: Vec::new(),
        differ: Vec::new(),
        head: Head::Never,
        has_variable: false,
    };
    let mut same: Vec<(Term, Term)> = Vec::new();
    let mut never = false;
    for atom in &rule.body {
        match atom {
            Atom::ClassAtom { pred, arg } => {
                let t = reader.term(arg);
                reader.check(pred)?;
                body.classes.push((pred.clone(), t));
            }
            Atom::ObjectPropertyAtom { pred, args } => {
                let (p, s, o) = reader.role(pred, args);
                match p.0.as_ref() {
                    OWL_TOP_OBJECT_PROPERTY => {}
                    OWL_BOTTOM_OBJECT_PROPERTY => never = true,
                    _ => body.roles.push((p, s, o)),
                }
            }
            Atom::SameIndividualAtom(a, b) => same.push((reader.term(a), reader.term(b))),
            Atom::DifferentIndividualsAtom(a, b) => {
                body.differ.push((reader.term(a), reader.term(b)));
            }
            Atom::DataPropertyAtom { pred, args } => {
                let (ce, t) = reader.data_property(pred, args)?;
                body.classes.push((ce, t));
            }
            // Read with the property atom that binds its variable.
            Atom::DataRangeAtom { .. } => {}
            Atom::BuiltInAtom { .. } => return Err("Rule: SWRL built-in atom".to_owned()),
        }
    }
    // Each head, with an equality it adds to the body.
    #[allow(clippy::type_complexity)]
    let mut heads: Vec<(Head<A>, Option<(Term, Term)>)> = Vec::new();
    for atom in &rule.head {
        heads.push(match atom {
            Atom::ClassAtom { pred, arg } => {
                let t = reader.term(arg);
                reader.check(pred)?;
                (Head::Class(pred.clone(), t), None)
            }
            Atom::ObjectPropertyAtom { pred, args } => {
                let (p, s, o) = reader.role(pred, args);
                match p.0.as_ref() {
                    OWL_TOP_OBJECT_PROPERTY => continue,
                    // No pair is in it, so the head is a contradiction.
                    OWL_BOTTOM_OBJECT_PROPERTY => (Head::Never, None),
                    _ => (Head::Role(p, s, o), None),
                }
            }
            Atom::SameIndividualAtom(a, b) => (Head::Same(reader.term(a), reader.term(b)), None),
            // `B → t ≠ u` is `B, t = u → ⊥`.
            Atom::DifferentIndividualsAtom(a, b) => {
                (Head::Never, Some((reader.term(a), reader.term(b))))
            }
            Atom::DataPropertyAtom { pred, args } => {
                let (ce, t) = reader.data_property_head(pred, args)?;
                (Head::Class(ce, t), None)
            }
            Atom::DataRangeAtom { .. } => {
                return Err("Rule: SWRL data range atom in the head".to_owned());
            }
            Atom::BuiltInAtom { .. } => return Err("Rule: SWRL built-in atom".to_owned()),
        });
    }
    // A property atom inside `data_property_head` can still refuse the rule, so nothing is
    // returned before every atom has been read.
    if rule.head.is_empty() {
        heads.push((Head::Never, None));
    }
    if never {
        return Ok(Vec::new());
    }
    body.has_variable = !reader.variables.is_empty();
    let mut out = Vec::new();
    for (head, extra) in heads {
        let mut c = body.clone();
        c.head = head;
        let mut merges = same.clone();
        merges.extend(extra);
        while let Some((a, b)) = merges.pop() {
            unify(&mut c, a, b, &mut merges, facts, names);
        }
        c.classes.retain(|(ce, _)| !is_class(ce, OWL_THING_IRI));
        if matches!(&c.head, Head::Class(ce, _) if is_class(ce, OWL_NOTHING_IRI)) {
            c.head = Head::Never;
        }
        tidy(&mut c);
        if !is_vacuous(&c) {
            out.push(c);
        }
    }
    Ok(out)
}

/// Make `a = b` true of `c` by writing one for the other. A variable stands for a named
/// individual only, which an anonymous individual replacing it must keep saying.
fn unify<A: ForIRI>(
    c: &mut Clause<A>,
    a: Term,
    b: Term,
    merges: &mut [(Term, Term)],
    facts: &Facts<A>,
    names: &Names<A>,
) {
    let (from, to) = match (a, b) {
        _ if a == b => return,
        (Term::Var(_), _) => (a, b),
        (_, Term::Var(_)) => (b, a),
        (Term::Ind(_), Term::Ind(j)) => {
            c.classes
                .push((CE::ObjectOneOf(vec![facts.individuals[j].clone()]), a));
            return;
        }
    };
    if matches!(to, Term::Ind(i) if i >= facts.named) {
        c.classes.push((CE::Class(names.named.clone()), to));
    }
    substitute(c, |t| if t == from { to } else { t });
    for (x, y) in merges {
        for t in [x, y] {
            if *t == from {
                *t = to;
            }
        }
    }
}

fn substitute<A: ForIRI>(c: &mut Clause<A>, f: impl Fn(Term) -> Term) {
    for (_, t) in &mut c.classes {
        *t = f(*t);
    }
    for (_, s, o) in &mut c.roles {
        (*s, *o) = (f(*s), f(*o));
    }
    for (s, o) in &mut c.differ {
        (*s, *o) = (f(*s), f(*o));
    }
    match &mut c.head {
        Head::Class(_, t) => *t = f(*t),
        Head::Role(_, s, o) | Head::Same(s, o) => (*s, *o) = (f(*s), f(*o)),
        Head::Never => {}
    }
}

fn tidy<A: ForIRI>(c: &mut Clause<A>) {
    c.classes.sort_unstable();
    c.classes.dedup();
    c.roles.sort_unstable();
    c.roles.dedup();
    c.differ.sort_unstable();
    c.differ.dedup();
}

/// Whether `c` holds in every interpretation: its body cannot hold, or states its head.
fn is_vacuous<A: ForIRI>(c: &Clause<A>) -> bool {
    c.differ.iter().any(|(a, b)| a == b)
        || c.classes
            .iter()
            .any(|(ce, _)| is_class(ce, OWL_NOTHING_IRI))
        || match &c.head {
            Head::Class(ce, t) => {
                is_class(ce, OWL_THING_IRI) || c.classes.iter().any(|(b, u)| b == ce && u == t)
            }
            Head::Role(p, s, o) => c.roles.iter().any(|(q, x, y)| q == p && x == s && y == o),
            Head::Same(s, o) => s == o,
            Head::Never => false,
        }
}

fn body_terms<A: ForIRI>(c: &Clause<A>) -> BTreeSet<Term> {
    let mut out: BTreeSet<Term> = c.classes.iter().map(|(_, t)| *t).collect();
    out.extend(c.roles.iter().flat_map(|(_, s, o)| [*s, *o]));
    out.extend(c.differ.iter().flat_map(|(s, o)| [*s, *o]));
    out
}

fn head_terms<A: ForIRI>(c: &Clause<A>) -> Vec<Term> {
    match &c.head {
        Head::Class(_, t) => vec![*t],
        Head::Role(_, s, o) | Head::Same(s, o) => vec![*s, *o],
        Head::Never => vec![],
    }
}

/// Whether `c` has variables only, all joined through its role atoms.
fn is_connected<A: ForIRI>(c: &Clause<A>) -> bool {
    let mut terms = body_terms(c);
    terms.extend(head_terms(c));
    if terms.iter().any(|t| matches!(t, Term::Ind(_))) {
        return false;
    }
    let Some(&first) = terms.iter().next() else {
        return false;
    };
    let mut reached = BTreeSet::from([first]);
    loop {
        let before = reached.len();
        for (_, s, o) in &c.roles {
            if reached.contains(s) || reached.contains(o) {
                reached.extend([*s, *o]);
            }
        }
        if reached.len() == before {
            return reached == terms;
        }
    }
}

/// Identify all variables of `c`.
fn collapse<A: ForIRI>(c: &mut Clause<A>) {
    substitute(c, |_| Term::Var(0));
    tidy(c);
}

/// How a rule uses its data variables: each one bound by a single property atom of the body, and
/// used elsewhere only by data range atoms of the body.
type DataVariables<A> = HashMap<String, Vec<DataRange<A>>>;

const DATA_VARIABLE: &str = "Rule: SWRL data variable outside one data property atom";

fn data_variables<A: ForIRI>(rule: &Rule<A>) -> Result<DataVariables<A>, String> {
    if rule
        .body
        .iter()
        .chain(&rule.head)
        .any(|a| matches!(a, Atom::BuiltInAtom { .. }))
    {
        return Err("Rule: SWRL built-in atom".to_owned());
    }
    let mut bound: DataVariables<A> = HashMap::new();
    let mut ranged: Vec<(&str, &DataRange<A>)> = Vec::new();
    for atom in &rule.body {
        match atom {
            Atom::DataPropertyAtom { args, .. } => {
                if let DArgument::Variable(v) = &args.1
                    && bound.insert(v.0.to_string(), Vec::new()).is_some()
                {
                    return Err(DATA_VARIABLE.to_owned());
                }
            }
            Atom::DataRangeAtom { pred, arg } => match arg {
                DArgument::Variable(v) => ranged.push((v.0.as_ref(), pred)),
                DArgument::Literal(_) => {
                    return Err("Rule: SWRL data range atom on a literal".to_owned());
                }
            },
            _ => {}
        }
    }
    for (v, range) in ranged {
        match bound.get_mut(v) {
            Some(ranges) => ranges.push(range.clone()),
            None => return Err(DATA_VARIABLE.to_owned()),
        }
    }
    // A variable for both a value and an individual is not SWRL.
    let individual =
        |v: &IArgument<A>| matches!(v, IArgument::Variable(v) if bound.contains_key(v.0.as_ref()));
    let mixed = rule.body.iter().chain(&rule.head).any(|a| match a {
        Atom::ClassAtom { arg, .. } => individual(arg),
        Atom::ObjectPropertyAtom { args: (a, b), .. }
        | Atom::SameIndividualAtom(a, b)
        | Atom::DifferentIndividualsAtom(a, b) => individual(a) || individual(b),
        Atom::DataPropertyAtom { args, .. } => {
            matches!(&args.0, DArgument::Variable(v) if bound.contains_key(v.0.as_ref()))
        }
        _ => false,
    });
    if mixed {
        return Err("Rule: SWRL variable for both a value and an individual".to_owned());
    }
    Ok(bound)
}

struct Reader<'a, A: ForIRI> {
    facts: &'a Facts<A>,
    variables: HashMap<String, usize>,
    vocab: Vocabulary,
    pool: ConceptPool,
    data: DataVariables<A>,
}

impl<A: ForIRI> Reader<'_, A> {
    fn variable(&mut self, iri: &str) -> Term {
        let n = self.variables.len();
        Term::Var(*self.variables.entry(iri.to_owned()).or_insert(n))
    }

    fn term(&mut self, arg: &IArgument<A>) -> Term {
        match arg {
            IArgument::Variable(v) => self.variable(v.0.as_ref()),
            IArgument::Individual(i) => Term::Ind(self.facts.index[i]),
        }
    }

    /// The named role of an atom, with its arguments turned round for an inverse.
    fn role(
        &mut self,
        ope: &OPE<A>,
        (a, b): &(IArgument<A>, IArgument<A>),
    ) -> (ObjectProperty<A>, Term, Term) {
        let (a, b) = (self.term(a), self.term(b));
        match ope {
            OPE::ObjectProperty(p) => (p.clone(), a, b),
            OPE::InverseObjectProperty(p) => (p.clone(), b, a),
        }
    }

    /// Refuse a class expression that conversion would drop or approximate.
    fn check(&mut self, ce: &CE<A>) -> Result<(), String> {
        match crate::convert_class_expression(ce, &mut self.vocab, &mut self.pool) {
            Ok(_) => Ok(()),
            Err(ConversionError::UnsupportedConcept { kind }) => {
                Err(format!("Rule: unsupported concept in a SWRL atom ({kind})"))
            }
            Err(_) => Err("Rule: unsupported data range in a SWRL atom".to_owned()),
        }
    }

    fn subject(&mut self, arg: &DArgument<A>) -> Result<Term, String> {
        match arg {
            DArgument::Variable(v) => Ok(self.variable(v.0.as_ref())),
            DArgument::Literal(_) => Err("Rule: SWRL data property atom on a literal".to_owned()),
        }
    }

    /// `d(t, "v")` is `DataHasValue(d "v")(t)`; `d(t, ?v), D1(?v), …` is
    /// `DataSomeValuesFrom(d D1 ⊓ …)(t)`.
    fn data_property(
        &mut self,
        dp: &DataProperty<A>,
        (s, v): &(DArgument<A>, DArgument<A>),
    ) -> Result<(CE<A>, Term), String> {
        let t = self.subject(s)?;
        let ce = match v {
            DArgument::Literal(l) => CE::DataHasValue {
                dp: dp.clone(),
                l: l.clone(),
            },
            DArgument::Variable(v) => {
                let mut ranges = self.data.get(v.0.as_ref()).cloned().unwrap_or_default();
                ranges.sort_unstable();
                ranges.dedup();
                let dr = match ranges.len() {
                    0 => DataRange::Datatype(
                        Build::new().datatype("http://www.w3.org/2000/01/rdf-schema#Literal"),
                    ),
                    1 => ranges.remove(0),
                    _ => DataRange::DataIntersectionOf(ranges),
                };
                CE::DataSomeValuesFrom { dp: dp.clone(), dr }
            }
        };
        self.check(&ce)?;
        Ok((ce, t))
    }

    fn data_property_head(
        &mut self,
        dp: &DataProperty<A>,
        args: &(DArgument<A>, DArgument<A>),
    ) -> Result<(CE<A>, Term), String> {
        if matches!(args.1, DArgument::Variable(_)) {
            return Err(DATA_VARIABLE.to_owned());
        }
        self.data_property(dp, args)
    }
}

/// How to fold a clause: the variables to ground, and where the fold ends.
#[derive(Clone, Debug)]
struct Plan {
    ground: Vec<usize>,
    /// The term the head is stated of, and whether that is the second one of a binary head.
    root: Option<Term>,
    turned: bool,
    /// Axioms for one grounding, and over all of them.
    per_instance: usize,
    axioms: usize,
    /// The groundings to write; all of them if `None`.
    bindings: Option<BTreeSet<Vec<usize>>>,
}

/// The cheapest [`Plan`] for `c`: fewest grounded variables, then fewest links, then fewest
/// inverse roles.
fn plan<A: ForIRI>(c: &Clause<A>, facts: &Facts<A>, names: &Names<A>) -> Option<Plan> {
    let mut terms = body_terms(c);
    terms.extend(head_terms(c));
    let vars: Vec<usize> = terms
        .iter()
        .filter_map(|t| match t {
            Term::Var(v) => Some(*v),
            Term::Ind(_) => None,
        })
        .collect();
    let roots: Vec<(Option<Term>, bool)> = match &c.head {
        Head::Class(_, t) => vec![(Some(*t), false)],
        Head::Role(_, s, o) | Head::Same(s, o) => vec![(Some(*s), false), (Some(*o), true)],
        Head::Never if terms.is_empty() => vec![(None, false)],
        Head::Never => terms.iter().map(|t| (Some(*t), false)).collect(),
    };
    let mut tried = 0;
    for size in 0..=vars.len() {
        let mut best: Option<((usize, usize, usize), Plan)> = None;
        let mut pick: Vec<usize> = (0..size).collect();
        loop {
            tried += 1;
            if tried > PLAN_LIMIT {
                return None;
            }
            let ground: Vec<usize> = pick.iter().map(|&i| vars[i]).collect();
            for &(root, turned) in &roots {
                let mut plan = Plan {
                    ground: ground.clone(),
                    root,
                    turned,
                    per_instance: 0,
                    axioms: 0,
                    bindings: None,
                };
                // Distinct stand-ins for the grounded variables, past every individual.
                let base = facts.individuals.len();
                let mut trial = Emit::new(facts, names);
                let stand_in = |t: Term| match t {
                    Term::Var(v) => ground
                        .iter()
                        .position(|&g| g == v)
                        .map_or(t, |i| Term::Ind(base + i)),
                    Term::Ind(_) => t,
                };
                if trial.fold(c, &plan, stand_in).is_none() {
                    continue;
                }
                let copies = (0..size).fold(1usize, |n, _| n.saturating_mul(facts.named));
                plan.per_instance = trial.axioms.len().max(1);
                plan.axioms = plan.per_instance.saturating_mul(copies);
                let key = (trial.links, trial.inverses, trial.axioms.len());
                if best.as_ref().is_none_or(|(k, _)| key < *k) {
                    best = Some((key, plan));
                }
            }
            // The next choice of `size` variables.
            let Some(i) = (0..size).rev().find(|&i| pick[i] < vars.len() - size + i) else {
                break;
            };
            pick[i] += 1;
            for j in i + 1..size {
                pick[j] = pick[j - 1] + 1;
            }
        }
        if let Some((_, plan)) = best {
            return Some(plan);
        }
    }
    None
}

/// Writes the axioms.
struct Emit<'a, A: ForIRI> {
    facts: &'a Facts<A>,
    names: &'a Names<A>,
    /// Each axiom with the number of its rule.
    axioms: Vec<(C<A>, usize)>,
    /// The fresh class of each defined expression, per rule: an axiom has one source.
    defined: HashMap<(usize, CE<A>), Class<A>>,
    uses_named: bool,
    uses_link: bool,
    links: usize,
    inverses: usize,
    /// Rules with an instance that was not written.
    unwritten: BTreeSet<usize>,
}

/// One fold: what it has still to place.
struct Fold<'c, A: ForIRI> {
    clause: &'c Clause<A>,
    roles: Vec<bool>,
    classes: Vec<bool>,
    differ: Vec<bool>,
    /// Free variables with a place in the tree, and individuals already written out.
    placed: BTreeSet<Term>,
    /// The part of each free variable: those that role atoms between free variables join.
    part: HashMap<usize, usize>,
    /// The parts some variable of which has a place.
    begun: HashSet<usize>,
}

impl<'a, A: ForIRI> Emit<'a, A> {
    fn new(facts: &'a Facts<A>, names: &'a Names<A>) -> Self {
        Self {
            facts,
            names,
            axioms: Vec::new(),
            defined: HashMap::new(),
            uses_named: false,
            uses_link: false,
            links: 0,
            inverses: 0,
            unwritten: BTreeSet::new(),
        }
    }

    fn individual(&self, i: usize) -> Individual<A> {
        match self.facts.individuals.get(i) {
            Some(x) => x.clone(),
            // A stand-in of `plan`.
            None => Individual::Named(
                self.names
                    .build
                    .named_individual(format!("{RULE_IRI_PREFIX}any:{i}")),
            ),
        }
    }

    fn nominal(&self, i: usize) -> CE<A> {
        CE::ObjectOneOf(vec![self.individual(i)])
    }

    /// The axioms of `c` for one assignment of its grounded variables.
    ///
    /// The plan was tried with distinct individuals for the grounded variables, but here two of
    /// them, or one and a constant of the rule, can be the same. So [`Self::fold`] decides by
    /// the free variables alone. Should an instance not fold all the same, the rule is dropped.
    fn instance(&mut self, c: &Clause<A>, plan: &Plan, value: &[usize]) {
        let done = self.fold(c, plan, |t| match t {
            Term::Var(v) => plan
                .ground
                .iter()
                .position(|&g| g == v)
                .map_or(t, |i| Term::Ind(value[i])),
            Term::Ind(_) => t,
        });
        if done.is_none() || refuse_instance() {
            self.unwritten.insert(c.rule);
        }
    }

    /// The axioms of `c` for the assignments of its grounded variables.
    fn ground(&mut self, c: &Clause<A>, plan: &Plan) {
        if let Some(bindings) = &plan.bindings {
            for value in bindings {
                self.instance(c, plan, value);
            }
            return;
        }
        let mut value = vec![0usize; plan.ground.len()];
        loop {
            self.instance(c, plan, &value);
            let Some(i) = (0..value.len())
                .rev()
                .find(|&i| value[i] + 1 < self.facts.named)
            else {
                return;
            };
            value[i] += 1;
            value[i + 1..].fill(0);
        }
    }

    /// The axioms of `c` under `f`. `None` when the free variables do not form a tree.
    #[allow(clippy::many_single_char_names)] // a clause, a role and its ends
    fn fold(&mut self, c: &Clause<A>, plan: &Plan, f: impl Fn(Term) -> Term) -> Option<()> {
        let mut c = c.clone();
        substitute(&mut c, &f);
        tidy(&mut c);
        if is_vacuous(&c) {
            return Some(());
        }
        let free = |t: Term| matches!(t, Term::Var(_));
        if c.differ.iter().any(|(a, b)| free(*a) && free(*b)) {
            return None;
        }
        let Some(root) = plan.root.map(&f) else {
            // Nothing in the body or the head: a contradiction as it stands.
            let all = if c.has_variable {
                self.uses_named = true;
                CE::Class(self.names.named.clone())
            } else {
                self.names.thing()
            };
            self.push(c.rule, included(all, self.names.nothing()));
            return Some(());
        };
        // The other side of a binary head must be an individual.
        let other = match &c.head {
            Head::Role(_, s, o) | Head::Same(s, o) => match if plan.turned { *s } else { *o } {
                Term::Ind(i) => Some(i),
                Term::Var(_) => return None,
            },
            _ => None,
        };
        let mut fold = Fold {
            clause: &c,
            roles: vec![false; c.roles.len()],
            classes: vec![false; c.classes.len()],
            differ: vec![false; c.differ.len()],
            placed: BTreeSet::from([root]),
            part: variable_parts(&c),
            begun: HashSet::new(),
        };
        let mut conjuncts = self.visit(&mut fold, root)?;
        // Body parts the head's subject does not reach.
        while let Some(t) = fold.unplaced() {
            fold.placed.insert(t);
            let part = self.visit(&mut fold, t)?;
            let link = self.link(c.rule, part);
            conjuncts.push(link);
        }
        if [&fold.roles, &fold.classes, &fold.differ]
            .iter()
            .any(|v| v.contains(&false))
        {
            // An atom was left out.
            return None;
        }
        if let (Term::Ind(i), 1) = (root, conjuncts.len()) {
            // Only the nominal: the head is a fact.
            let a = self.individual(i);
            let fact: C<A> = match (&c.head, other) {
                (Head::Class(ce, _), _) => ClassAssertion::new(ce.clone(), a).into(),
                (Head::Role(p, ..), Some(b)) => {
                    let b = self.individual(b);
                    let (s, o) = if plan.turned { (b, a) } else { (a, b) };
                    ObjectPropertyAssertion::new(OPE::ObjectProperty(p.clone()), s, o).into()
                }
                (Head::Same(..), Some(b)) => SameIndividual(vec![a, self.individual(b)]).into(),
                _ => ClassAssertion::new(self.names.nothing(), a).into(),
            };
            self.push(c.rule, fact);
            return Some(());
        }
        let sup = match (&c.head, other) {
            (Head::Class(ce, _), _) => ce.clone(),
            (Head::Role(p, ..), Some(b)) => CE::ObjectSomeValuesFrom {
                ope: self.direction(p, plan.turned),
                bce: Box::new(self.nominal(b)),
            },
            (Head::Same(..), Some(b)) => self.nominal(b),
            _ => self.names.nothing(),
        };
        let sub = conjunction(conjuncts);
        self.push(c.rule, included(sub, sup));
        Some(())
    }

    fn push(&mut self, rule: usize, c: impl Into<C<A>>) {
        self.axioms.push((c.into(), rule));
    }

    fn direction(&mut self, p: &ObjectProperty<A>, inverse: bool) -> OPE<A> {
        if inverse {
            self.inverses += 1;
            OPE::InverseObjectProperty(p.clone())
        } else {
            OPE::ObjectProperty(p.clone())
        }
    }

    /// A fresh class that contains `ce`.
    fn define(&mut self, rule: usize, ce: CE<A>) -> CE<A> {
        if matches!(ce, CE::Class(_)) {
            return ce;
        }
        let key = (rule, ce);
        if let Some(c) = self.defined.get(&key) {
            return CE::Class(c.clone());
        }
        let class = self
            .names
            .build
            .class(format!("{RULE_IRI_PREFIX}{rule}:{}", self.defined.len()));
        self.push(rule, included(key.1.clone(), CE::Class(class.clone())));
        self.defined.insert(key, class.clone());
        CE::Class(class)
    }

    /// A class that contains `∃ope.(conjuncts)`. A nominal alone stays in place.
    fn exists(&mut self, rule: usize, ope: OPE<A>, mut conjuncts: Vec<CE<A>>) -> CE<A> {
        if conjuncts
            .iter()
            .any(|ce| matches!(ce, CE::ObjectComplementOf(_)))
        {
            // A negation makes the filler's axiom a disjunction. Only an `ope`-successor needs
            // it, so ask for that first: else it splits on every individual.
            let back = match &ope {
                OPE::ObjectProperty(p) => OPE::InverseObjectProperty(p.clone()),
                OPE::InverseObjectProperty(p) => OPE::ObjectProperty(p.clone()),
            };
            let thing = self.names.thing();
            conjuncts.push(self.define(
                rule,
                CE::ObjectSomeValuesFrom {
                    ope: back,
                    bce: Box::new(thing),
                },
            ));
        }
        let filler = if conjuncts.len() == 1 && matches!(conjuncts[0], CE::ObjectOneOf(_)) {
            conjuncts.remove(0)
        } else {
            self.define(rule, conjunction(conjuncts))
        };
        self.define(
            rule,
            CE::ObjectSomeValuesFrom {
                ope,
                bce: Box::new(filler),
            },
        )
    }

    /// A class that contains every individual if some element is in all of `part`: every
    /// individual has a link to the hub.
    fn link(&mut self, rule: usize, part: Vec<CE<A>>) -> CE<A> {
        self.uses_link = true;
        self.links += 1;
        let link = self.names.link.clone();
        let from_hub = self.exists(rule, OPE::InverseObjectProperty(link.clone()), part);
        self.exists(
            rule,
            OPE::ObjectProperty(link),
            vec![self.nominal(0), from_hub],
        )
    }

    /// What the body says of `t` and the part of the tree below it, as a conjunction.
    ///
    /// Each connected part of the free variables is one tree. An individual leads into a part
    /// only if no variable of it has a place yet; else it is a leaf, and the variables of the
    /// part state their atoms with it. So `None` depends only on the atoms between free
    /// variables (a cycle), never on which individuals coincide.
    fn visit(&mut self, fold: &mut Fold<'_, A>, t: Term) -> Option<Vec<CE<A>>> {
        let clause = fold.clause;
        let mut out = vec![match t {
            Term::Var(_) => {
                self.uses_named = true;
                CE::Class(self.names.named.clone())
            }
            Term::Ind(i) => self.nominal(i),
        }];
        for (i, (ce, u)) in clause.classes.iter().enumerate() {
            if *u == t && !std::mem::replace(&mut fold.classes[i], true) {
                self.uses_named |= matches!(ce, CE::Class(c) if *c == self.names.named);
                out.push(ce.clone());
            }
        }
        for (i, &(a, b)) in clause.differ.iter().enumerate() {
            let other = match (a, b) {
                (a, Term::Ind(j)) if a == t => j,
                (Term::Ind(j), b) if b == t => j,
                _ => continue,
            };
            if !std::mem::replace(&mut fold.differ[i], true) {
                out.push(CE::ObjectComplementOf(Box::new(self.nominal(other))));
            }
        }
        if let Term::Var(v) = t {
            fold.begun.insert(fold.part[&v]);
        }
        // A variable claims every neighbour before going down: a free variable has one place.
        let mut below: Vec<(usize, bool, Term, bool)> = Vec::new();
        for (i, (_, s, o)) in clause.roles.iter().enumerate() {
            if fold.roles[i] || (*s != t && *o != t) {
                continue;
            }
            let inverse = *s != t;
            let other = if inverse { *s } else { *o };
            let step = match (t, other) {
                (Term::Var(_), Term::Var(_)) => {
                    if !fold.placed.insert(other) {
                        return None;
                    }
                    (i, inverse, other, true)
                }
                (Term::Ind(_), Term::Var(v)) => {
                    if fold.begun.contains(&fold.part[&v]) {
                        // The variable states this atom.
                        continue;
                    }
                    fold.placed.insert(other);
                    (i, inverse, other, true)
                }
                // An individual is a leaf wherever it occurs again.
                (_, Term::Ind(_)) => (i, inverse, other, fold.placed.insert(other)),
            };
            fold.roles[i] = true;
            if matches!(t, Term::Ind(_)) {
                let class = self.step(fold, step)?;
                out.push(class);
            } else {
                below.push(step);
            }
        }
        for step in below {
            let class = self.step(fold, step)?;
            out.push(class);
        }
        Some(out)
    }

    /// `∃r.K` for the role atom `i` and its other end; `open`: that end is written out here.
    fn step(
        &mut self,
        fold: &mut Fold<'_, A>,
        (i, inverse, other, open): (usize, bool, Term, bool),
    ) -> Option<CE<A>> {
        let part = match (open, other) {
            (false, Term::Ind(j)) => vec![self.nominal(j)],
            _ => self.visit(fold, other)?,
        };
        let clause = fold.clause;
        let ope = self.direction(&clause.roles[i].0, inverse);
        Some(self.exists(clause.rule, ope, part))
    }
}

/// The connected parts of the free variables of `c`, each named by its least variable.
fn variable_parts<A: ForIRI>(c: &Clause<A>) -> HashMap<usize, usize> {
    let var = |t: Term| match t {
        Term::Var(v) => Some(v),
        Term::Ind(_) => None,
    };
    let mut part: HashMap<usize, usize> = body_terms(c)
        .into_iter()
        .chain(head_terms(c))
        .filter_map(var)
        .map(|v| (v, v))
        .collect();
    for (_, s, o) in &c.roles {
        if let (Some(s), Some(o)) = (var(*s), var(*o)) {
            let (a, b) = (part[&s], part[&o]);
            for p in part.values_mut().filter(|p| **p == a.max(b)) {
                *p = a.min(b);
            }
        }
    }
    part
}

#[cfg(test)]
thread_local! {
    /// Makes every instance count as unwritten.
    static REFUSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
fn refuse_instance() -> bool {
    REFUSE.get()
}

#[cfg(not(test))]
fn refuse_instance() -> bool {
    false
}

impl<A: ForIRI> Fold<'_, A> {
    /// A term without a place, of an atom without a place.
    fn unplaced(&self) -> Option<Term> {
        let classes = self.clause.classes.iter().zip(&self.classes);
        let roles = self.clause.roles.iter().zip(&self.roles);
        let differ = self.clause.differ.iter().zip(&self.differ);
        roles
            .filter(|(_, done)| !**done)
            .flat_map(|((_, s, o), _)| [*s, *o])
            .chain(classes.filter(|(_, done)| !**done).map(|((_, t), _)| *t))
            .chain(
                differ
                    .filter(|(_, done)| !**done)
                    .flat_map(|((s, o), _)| [*s, *o]),
            )
            .find(|t| !self.placed.contains(t))
    }
}

/// `sub ⊑ sup`. The constructor of horned-owl takes them the other way round.
fn included<A: ForIRI>(sub: CE<A>, sup: CE<A>) -> SubClassOf<A> {
    SubClassOf { sup, sub }
}

fn conjunction<A: ForIRI>(mut parts: Vec<CE<A>>) -> CE<A> {
    parts.sort_unstable();
    parts.dedup();
    if parts.len() == 1 {
        parts.remove(0)
    } else {
        CE::ObjectIntersectionOf(parts)
    }
}

#[cfg(test)]
#[path = "rules/tests.rs"]
mod tests;
