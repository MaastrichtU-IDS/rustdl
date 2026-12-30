//! Consistency of an ontology with SWRL rules, by a model of it without them.
//!
//! The wedge looks for a model of the ontology without its rules. If every rule instance over
//! the named individuals holds in that model, it is a model of the whole, and the answer is
//! "consistent" with the trust that a wedge model has anywhere else. No axiom that stands for a
//! rule enters an engine.
//!
//! If the body of an instance (possibly) holds and its head is not there, the head is asserted
//! and the wedge asked again. Such an assertion need not follow, but a model of more axioms is
//! still a model of these. So:
//!
//! - a model that passes the check proves consistency, whatever was asserted;
//! - a clash proves inconsistency only as long as nothing was asserted;
//! - everything else is [`RulesLast::Open`], and the caller reasons with the lowered rules.
//!
//! # Reading a model
//!
//! Bodies are read generously and heads strictly, so an atom in doubt can only make an instance
//! look violated:
//!
//! - *Classes.* A class is in the label of an individual's node or does not hold there. Class
//!   expressions have a name (`owl_dl_core::rules::RuleCheck`) that the engine derives like
//!   any other class.
//! - *Roles.* In the model a role holds its edges, those of its sub-roles, and what
//!   transitivity and chains compose. The composition is computed here from the role axioms.
//!   For bodies it runs over the whole graph with blocked nodes identified with their possible
//!   blockers ([`ModelView::folded`]), which covers every path of the unravelled model,
//!   through unnamed elements too. For heads it runs over edges between named individuals only.
//! - *Equality.* Two individuals are equal iff they share a node.

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use owl_dl_core::InternalOntology;
use owl_dl_core::ir::{ClassId, IndividualId, Role, RoleId};
use owl_dl_core::ontology::{Axiom, SubRolePath};
use owl_dl_core::rules::{CheckHead, CheckRule, CheckTerm, RuleCheck};
use owl_dl_tableau::hyper::HyperResult;
use owl_dl_tableau::model_view::ModelView;

use crate::{ConsistencyCache, WedgeWitness, wedge_input};

/// Times the wedge is asked before the lowered rules decide.
const ROUNDS: usize = 12;
/// Steps of one check: role pairs derived, and candidates tried for a variable.
const STEPS: usize = 20_000_000;
/// Steps between two looks at the clock.
const TICK: usize = 10_000;
/// Individuals tried for a query before an unnamed element.
const MEMBERS: usize = 16;
/// Assertions added in all.
const ASSERTIONS: usize = 100_000;

/// `RUSTDL_RULES_LAST` (**default ON**, `=0` reverts): look for a model without the SWRL rules
/// and check them on it, before reasoning with the axioms they are lowered to.
#[must_use]
pub(crate) fn rules_last_enabled() -> bool {
    std::env::var_os("RUSTDL_RULES_LAST").is_none_or(|v| v != "0")
}

/// A model of an ontology with its rules.
pub(crate) struct RulesModel {
    /// The classes of each individual, by id, and what may make the wedge's reading of the
    /// ontology incomplete.
    pub(crate) witness: WedgeWitness,
    /// [`ConsistencyCache::weaker_kb_gaps`].
    pub(crate) gaps: (usize, usize),
    view: ModelView,
}

pub(crate) enum RulesLast {
    Consistent(Box<RulesModel>),
    Inconsistent,
    Open,
}

/// An individual no query or ontology names, for the class a query asks about.
const PROBE: &str = "urn:rustdl-anon:rules-last";

/// What a model must have besides, for a query.
#[derive(Clone, Copy)]
pub(crate) struct Probe {
    /// The element: this individual, or some unnamed one.
    of: Option<IndividualId>,
    within: Option<ClassId>,
    outside: Option<ClassId>,
}

/// Decide the consistency of `internal`, or of `internal` with `probe`. `Inconsistent` is about
/// both together.
pub(crate) fn rules_last(
    internal: &InternalOntology,
    probe: Option<Probe>,
    deadline: Option<Instant>,
) -> RulesLast {
    rules_last_until(internal, probe, share(deadline))
}

/// [`rules_last`] with the check's own deadline.
fn rules_last_until(
    internal: &InternalOntology,
    probe: Option<Probe>,
    deadline: Instant,
) -> RulesLast {
    let Some(check) = internal.rule_check.as_ref().filter(|_| applies(internal)) else {
        return RulesLast::Open;
    };
    let started = Instant::now();
    let mut rounds = 0;
    let result = decide(check, probe, deadline, &mut rounds);
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        let verdict = match &result {
            RulesLast::Consistent(_) => "consistent",
            RulesLast::Inconsistent => "inconsistent",
            RulesLast::Open => "open",
        };
        eprintln!(
            "rules last: {verdict} after {rounds} round(s), {} ms, probe={}",
            started.elapsed().as_millis(),
            probe.is_some()
        );
    }
    result
}

/// Whether some element of a model of `internal` is in `sub` (if any) and not in `sup` (if any):
/// the answer to a class query that the rules can matter to. `None` leaves it to the caller.
///
/// `Some(false)` is also the answer when `internal` has no model.
///
/// A wedge that dropped a clause gives no answer here: the caller has an engine that did not.
pub(crate) fn rules_last_query(
    internal: &InternalOntology,
    sub: Option<ClassId>,
    sup: Option<ClassId>,
    closure: Option<&owl_dl_saturation::Subsumers>,
) -> Option<bool> {
    // The rules cannot change this answer, or the EL closure has it: the usual route reports
    // more about it.
    let derived = |c: &owl_dl_saturation::Subsumers| {
        sub.is_some_and(|b| c.is_unsatisfiable(b) || sup.is_some_and(|p| c.contains(b, p)))
    };
    if internal.beside_rules_for(sub).is_some()
        || closure.is_some_and(derived)
        || crate::classify::is_pure_el(internal)
    {
        return None;
    }
    let deadline = share(None);
    let within = |of: Option<IndividualId>| {
        let probe = of.is_some() || sub.is_some() || sup.is_some();
        let probe = probe.then_some(Probe {
            of,
            within: sub,
            outside: sup,
        });
        match rules_last_until(internal, probe, deadline) {
            RulesLast::Consistent(m) if m.gaps == (0, 0) => Ok(m.witness),
            RulesLast::Inconsistent => Err(Some(false)),
            RulesLast::Consistent(_) | RulesLast::Open => Err(None),
        }
    };
    let Some(sub_id) = sub else {
        return within(None).map_or_else(|e| e, |_| Some(true));
    };
    // An individual of any model will do, and is much easier to reason with than another
    // element that a class of listed individuals must merge with one of these.
    let any = match rules_last_until(internal, None, deadline) {
        RulesLast::Consistent(m) if m.gaps == (0, 0) => m.witness,
        RulesLast::Inconsistent => return Some(false),
        RulesLast::Consistent(_) | RulesLast::Open => return None,
    };
    let members = members(&any, sub_id);
    let outside = |i: &usize| sup.is_none_or(|d| !any.0[*i].contains(&d));
    if members.iter().any(outside) {
        return Some(true);
    }
    for i in members.into_iter().take(MEMBERS) {
        if within(Some(individual(i))).is_ok() {
            return Some(true);
        }
    }
    within(None).map_or_else(|e| e, |_| Some(true))
}

/// The individuals in `class`.
fn members(model: &WedgeWitness, class: ClassId) -> Vec<usize> {
    let types = model.0.iter().enumerate();
    types
        .filter(|(_, types)| types.contains(&class))
        .map(|(i, _)| i)
        .collect()
}

fn individual(at: usize) -> IndividualId {
    IndividualId::new(u32::try_from(at).expect("fits u32"))
}

/// The deadline of a check whose caller has until `deadline`: half of that time, and half of a
/// consistency check's. After `Open` the caller starts over with the lowered rules, on the whole
/// of its own budget, which is not cut: where the wedge stalls without the rules it may not
/// stall with them.
fn share(deadline: Option<Instant>) -> Instant {
    let now = Instant::now();
    let own = std::time::Duration::from_millis(crate::consistency_fallback_ms());
    let whole = deadline.map_or(own, |d| d.saturating_duration_since(now).min(own));
    now + whole / 2
}

/// What the rules may add to a classification without them: each class of `classes` in
/// [`InternalOntology::beside_except`] against each one of `classes` that `known` does not
/// already have above it. `Some(n)`: nothing, by `n` pairs with a counter-model. `None`:
/// some pair is entailed or open.
///
/// `model`: the classes of each individual in a model with the rules.
pub(crate) fn listed_classes_unchanged(
    internal: &InternalOntology,
    model: &WedgeWitness,
    classes: &[ClassId],
    known: impl Fn(ClassId, ClassId) -> bool,
    deadline: Option<Instant>,
) -> Option<usize> {
    let deadline = share(deadline);
    let mut refuted = 0;
    for &c in internal
        .beside_except
        .iter()
        .filter(|c| classes.contains(c))
    {
        let mut open: Vec<ClassId> = classes.iter().copied().filter(|&d| !known(c, d)).collect();
        refuted += open.len();
        let listed = members(model, c);
        open.retain(|d| listed.iter().all(|&i| model.0[i].contains(d)));
        while let Some(&d) = open.first() {
            if std::env::var_os("RUSTDL_TRACE").is_some() {
                let iri = |c| internal.vocabulary.class_iri(c);
                eprintln!("rules last: is {} below {}?", iri(c), iri(d));
            }
            let other = listed.iter().find_map(|&i| {
                let probe = Probe {
                    of: Some(individual(i)),
                    within: Some(c),
                    outside: Some(d),
                };
                match rules_last_until(internal, Some(probe), deadline) {
                    RulesLast::Consistent(m) => Some(m.witness),
                    RulesLast::Inconsistent | RulesLast::Open => None,
                }
            })?;
            open.retain(|d| members(&other, c).iter().all(|&i| other.0[i].contains(d)));
            if open.first() == Some(&d) {
                return None;
            }
        }
    }
    Some(refuted)
}

/// Assertions `role(from, to)` between named individuals that the rules may entail.
pub(crate) struct PossibleEdges {
    /// Those with a role that some rule head reaches come first.
    pub(crate) edges: Vec<(IndividualId, RoleId, IndividualId)>,
    /// Some were not found.
    pub(crate) cut: bool,
}

/// Which `role(from, to)` with a role of `roles` is worth a proof. `None` without rules.
///
/// An assertion that is entailed holds in every model, so with a model at hand its edges are all
/// there is to try. Without one: the edges that the rules derive from `known`, each class atom
/// taken as true, and what the role axioms make of them; that can miss some.
///
/// Nothing here is a proof.
pub(crate) fn possible_edges(
    internal: &InternalOntology,
    known: &[(IndividualId, RoleId, IndividualId)],
    roles: &HashSet<RoleId>,
) -> Option<PossibleEdges> {
    let check = internal.rule_check.as_ref()?;
    let axioms = RoleAxioms::of(&check.ontology, &check.rules, roles);
    let deadline = share(None);
    let model = match rules_last_until(internal, None, deadline) {
        RulesLast::Consistent(m) => Some(m.view),
        RulesLast::Inconsistent | RulesLast::Open => None,
    };
    let steps = || Steps::new(STEPS, share(None));
    let read = model.and_then(|view| {
        let pairs = folded_pairs(&axioms, &view, &mut steps())?;
        Some((view, pairs, false))
    });
    let (view, pairs, cut) = if let Some(read) = read {
        read
    } else {
        let individuals = u32::try_from(internal.vocabulary.num_individuals()).ok()?;
        let view = ModelView {
            individuals: (0..individuals).collect(),
            labels: Vec::new(),
            edges: known
                .iter()
                .map(|&(a, r, b)| (r, a.index(), b.index()))
                .collect(),
            folded: (0..individuals).collect(),
        };
        let (pairs, cut) = derivable(check, &axioms, &view, &mut steps());
        (view, pairs, cut)
    };
    let mut names: HashMap<u32, Vec<IndividualId>> = HashMap::new();
    for &i in &check.named {
        if let Some(&n) = view.individuals.get(i.index() as usize) {
            names.entry(view.folded[n as usize]).or_default().push(i);
        }
    }
    let headed = axioms.reached(check.rules.iter().filter_map(|r| match r.head {
        CheckHead::Role(role, _, _) => Some(role),
        _ => None,
    }));
    let mut edges = Vec::new();
    for &(role, x, y) in pairs.all.iter().filter(|(r, _, _)| roles.contains(r)) {
        let (Some(from), Some(to)) = (names.get(&x), names.get(&y)) else {
            continue;
        };
        for &a in from {
            edges.extend(to.iter().map(|&b| (a, role, b)));
        }
    }
    edges.sort_unstable_by_key(|&(a, r, b)| (!headed.contains(&r), a, r, b));
    Some(PossibleEdges { edges, cut })
}

fn folded_pairs(axioms: &RoleAxioms, view: &ModelView, steps: &mut Steps) -> Option<Pairs> {
    let fold = |n: u32| view.folded[n as usize];
    Pairs::new(
        axioms,
        view.folded.iter().copied(),
        view.edges.iter().map(|&(r, x, y)| (r, fold(x), fold(y))),
        steps,
    )
}

/// The edges of `view` with all that the role heads of the rules add, whatever the classes are,
/// and whether the steps ran out before the end.
fn derivable(
    check: &RuleCheck,
    axioms: &RoleAxioms,
    view: &ModelView,
    steps: &mut Steps,
) -> (Pairs, bool) {
    let Some(pairs) = folded_pairs(axioms, view, steps) else {
        return (Pairs::default(), true);
    };
    let named: Vec<u32> = check.named.iter().map(|i| i.index()).collect();
    let mut reading = Reading {
        view,
        name: (0..)
            .zip(&view.individuals)
            .map(|(i, &n)| (n, IndividualId::new(i)))
            .collect(),
        unfold: named.iter().map(|&n| (n, vec![n])).collect(),
        named,
        classes: None,
        // Each node is a name here: what may hold and what does are the same.
        certain: Pairs::default(),
        possible: pairs,
    };
    loop {
        let mut heads = Vec::new();
        let rules = check
            .rules
            .iter()
            .filter(|r| matches!(r.head, CheckHead::Role(..)));
        let mut done = true;
        for rule in rules {
            done &= reading.instances(rule, steps, &mut heads).is_some();
        }
        let mut open: Vec<_> = heads
            .into_iter()
            .filter_map(|h| match h {
                CheckHead::Role(r, CheckTerm::Ind(a), CheckTerm::Ind(b)) => {
                    Some((r, a.index(), b.index()))
                }
                _ => None,
            })
            .collect();
        open.retain(|&(r, x, y)| !reading.possible.has(r, x, y));
        let news = !open.is_empty();
        done &= reading.possible.add(axioms, open, steps).is_some();
        if !(done && news) {
            return (reading.possible, !done);
        }
    }
}

fn applies(internal: &InternalOntology) -> bool {
    let Some(check) = internal
        .rule_check
        .as_ref()
        .filter(|_| rules_last_enabled())
    else {
        return false;
    };
    let plain = &check.ontology;
    let obstacle = if !crate::wedge_consistency_enabled() {
        "the wedge is off"
    } else if check.axioms != internal.axioms.len() {
        "axioms were added since conversion"
    } else if !crate::internal_has_individuals(plain) {
        "no individual"
    // These need a second look at a wedge model, which only the usual route gives.
    } else if crate::complex_disjoint::tiers(plain).is_some() {
        "complex disjointness"
    } else if crate::wedge_model_skips_data_counting(plain) {
        "data counting"
    } else {
        return true;
    };
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!("rules last: not used ({obstacle})");
    }
    false
}

fn decide(
    check: &RuleCheck,
    probe: Option<Probe>,
    deadline: Instant,
    rounds: &mut usize,
) -> RulesLast {
    let mut ontology: InternalOntology = (*check.ontology).clone();
    if let Some(probe) = probe {
        let unnamed = || ontology.vocabulary.intern_individual(PROBE);
        let individual = probe.of.unwrap_or_else(unnamed);
        let mut classes = vec![ontology.concepts.top()];
        classes.extend(probe.within.map(|c| ontology.concepts.atomic(c)));
        if let Some(c) = probe.outside {
            let c = ontology.concepts.atomic(c);
            classes.push(ontology.concepts.not(c));
        }
        for class in classes {
            ontology
                .axioms
                .push(Axiom::ClassAssertion { class, individual });
        }
    }
    if crate::reflexive_empty_clause_inconsistent(&ontology) {
        return RulesLast::Inconsistent;
    }
    let roles = RoleAxioms::of(&ontology, &check.rules, &HashSet::new());
    let mut asserted: HashSet<Axiom> = HashSet::new();
    while *rounds < ROUNDS && Instant::now() < deadline {
        *rounds += 1;
        let mut cache = ConsistencyCache::build(&wedge_input(&ontology));
        cache.hard_deadline = Some(deadline);
        let (verdict, model) = cache.decide_viewing(deadline);
        let (view, witness) = match (verdict, model) {
            (HyperResult::Unsat, _) if asserted.is_empty() => return RulesLast::Inconsistent,
            (HyperResult::Sat, Some(m)) => m,
            _ => return RulesLast::Open,
        };
        let mut steps = Steps::new(STEPS, deadline);
        let Some(missing) = violated(check, &roles, &view, &mut ontology, &mut steps) else {
            return RulesLast::Open;
        };
        if missing.is_empty() {
            // Beyond these, a class id means something else in the caller's ontology.
            let mut witness = witness;
            for types in &mut witness.0 {
                types.retain(|c| c.index() < check.classes);
            }
            let gaps = cache.weaker_kb_gaps();
            return RulesLast::Consistent(Box::new(RulesModel {
                witness,
                gaps,
                view,
            }));
        }
        for axiom in missing {
            // Asserted, and still not in the model: the engine does not say why.
            if !asserted.insert(axiom.clone()) || asserted.len() > ASSERTIONS {
                return RulesLast::Open;
            }
            ontology.axioms.push(axiom);
        }
    }
    RulesLast::Open
}

/// What is left to one check. Run out of either, the check says nothing.
struct Steps {
    left: usize,
    look: usize,
    deadline: Instant,
}

impl Steps {
    fn new(left: usize, deadline: Instant) -> Self {
        Self {
            left,
            look: left,
            deadline,
        }
    }

    fn take(&mut self, n: usize) -> Option<()> {
        if self.left <= self.look {
            if Instant::now() >= self.deadline {
                return None;
            }
            self.look = self.left.saturating_sub(TICK);
        }
        self.left = self.left.checked_sub(n)?;
        Some(())
    }
}

/// A role, read backwards if the flag is set.
type Letter = (RoleId, bool);

fn letter(r: Role) -> Letter {
    (r.role_id(), r.is_inverse())
}

/// The role axioms that compose the roles the rules use.
struct RoleAxioms {
    /// `word ⊑ role`.
    words: Vec<(Vec<Letter>, Letter)>,
    /// Where each role occurs in a word.
    occurs: HashMap<RoleId, Vec<(usize, usize)>>,
    reflexive: HashSet<RoleId>,
    used: HashSet<RoleId>,
}

impl RoleAxioms {
    /// Those of the rules and `also`.
    fn of(ontology: &InternalOntology, rules: &[CheckRule], also: &HashSet<RoleId>) -> Self {
        let mut all: Vec<(Vec<Letter>, Letter)> = Vec::new();
        let mut reflexive = HashSet::new();
        let flip = |(r, back): Letter| (r, !back);
        for axiom in &ontology.axioms {
            match axiom {
                Axiom::SubObjectPropertyOf { sub, sup } => {
                    let word = match sub {
                        SubRolePath::Role(r) => vec![letter(*r)],
                        SubRolePath::Chain(rs) => rs.iter().map(|r| letter(*r)).collect(),
                    };
                    all.push((word, letter(*sup)));
                }
                Axiom::EquivalentObjectProperties(rs) => {
                    for a in rs {
                        for b in rs.iter().filter(|b| *b != a) {
                            all.push((vec![letter(*a)], letter(*b)));
                        }
                    }
                }
                Axiom::InverseObjectProperties(a, b) => {
                    all.push((vec![letter(*a)], flip(letter(*b))));
                    all.push((vec![letter(*b)], flip(letter(*a))));
                }
                Axiom::SymmetricRole(r) => all.push((vec![letter(*r)], flip(letter(*r)))),
                Axiom::TransitiveRole(r) => all.push((vec![letter(*r); 2], letter(*r))),
                Axiom::ReflexiveRole(r) => {
                    reflexive.insert(r.role_id());
                }
                _ => {}
            }
        }
        let mut used: HashSet<RoleId> = also.clone();
        for rule in rules {
            used.extend(rule.roles.iter().map(|(r, _, _)| *r));
            if let CheckHead::Role(r, _, _) = rule.head {
                used.insert(r);
            }
        }
        loop {
            let before = used.len();
            for (word, sup) in &all {
                if used.contains(&sup.0) {
                    used.extend(word.iter().map(|l| l.0));
                }
            }
            if used.len() == before {
                break;
            }
        }
        all.retain(|(_, sup)| used.contains(&sup.0));
        let mut occurs: HashMap<RoleId, Vec<(usize, usize)>> = HashMap::new();
        for (w, (word, _)) in all.iter().enumerate() {
            for (at, l) in word.iter().enumerate() {
                occurs.entry(l.0).or_default().push((w, at));
            }
        }
        Self {
            words: all,
            occurs,
            reflexive,
            used,
        }
    }
}

impl RoleAxioms {
    /// `from` and every role that some axiom makes of them.
    fn reached(&self, from: impl Iterator<Item = RoleId>) -> HashSet<RoleId> {
        let mut out: HashSet<RoleId> = from.collect();
        loop {
            let before = out.len();
            for (word, sup) in &self.words {
                if word.iter().any(|l| out.contains(&l.0)) {
                    out.insert(sup.0);
                }
            }
            if out.len() == before {
                return out;
            }
        }
    }
}

/// Role pairs, closed under [`RoleAxioms`].
#[derive(Default)]
struct Pairs {
    all: HashSet<(RoleId, u32, u32)>,
    /// `(role, backwards, from)` to every end.
    ends: HashMap<(RoleId, bool, u32), Vec<u32>>,
}

impl Pairs {
    fn new(
        axioms: &RoleAxioms,
        nodes: impl Iterator<Item = u32>,
        edges: impl Iterator<Item = (RoleId, u32, u32)>,
        steps: &mut Steps,
    ) -> Option<Self> {
        let mut out = Self::default();
        let mut open: Vec<_> = edges.filter(|(r, _, _)| axioms.used.contains(r)).collect();
        for n in nodes {
            open.extend(axioms.reflexive.iter().map(|&r| (r, n, n)));
        }
        out.add(axioms, open, steps)?;
        Some(out)
    }

    fn has(&self, role: RoleId, from: u32, to: u32) -> bool {
        self.all.contains(&(role, from, to))
    }

    fn from(&self, (role, back): Letter, from: u32) -> &[u32] {
        self.ends
            .get(&(role, back, from))
            .map_or(&[], Vec::as_slice)
    }

    /// The nodes a path that reads `word` from `start` can end at.
    fn follow(
        &self,
        word: impl Iterator<Item = Letter>,
        start: u32,
        steps: &mut Steps,
    ) -> Option<Vec<u32>> {
        let mut at = vec![start];
        for l in word {
            let mut next: Vec<u32> = Vec::new();
            for &n in &at {
                let ends = self.from(l, n);
                steps.take(ends.len() + 1)?;
                next.extend(ends);
            }
            next.sort_unstable();
            next.dedup();
            at = next;
        }
        Some(at)
    }

    /// Add `open` and what follows. `None` when the steps run out.
    fn add(
        &mut self,
        axioms: &RoleAxioms,
        mut open: Vec<(RoleId, u32, u32)>,
        steps: &mut Steps,
    ) -> Option<()> {
        while let Some((role, x, y)) = open.pop() {
            steps.take(1)?;
            if !self.all.insert((role, x, y)) {
                continue;
            }
            self.ends.entry((role, false, x)).or_default().push(y);
            self.ends.entry((role, true, y)).or_default().push(x);
            for &(w, at) in axioms.occurs.get(&role).into_iter().flatten() {
                let (word, sup) = &axioms.words[w];
                let (first, last) = if word[at].1 { (y, x) } else { (x, y) };
                let before = word[..at].iter().rev().map(|&(r, back)| (r, !back));
                let starts = self.follow(before, first, steps)?;
                let ends = self.follow(word[at + 1..].iter().copied(), last, steps)?;
                steps.take(starts.len().saturating_mul(ends.len()))?;
                for &s in &starts {
                    for &e in &ends {
                        let (s, e) = if sup.1 { (e, s) } else { (s, e) };
                        if !self.has(sup.0, s, e) {
                            open.push((sup.0, s, e));
                        }
                    }
                }
            }
        }
        Some(())
    }
}

/// The model as the rules see it.
struct Reading<'a> {
    view: &'a ModelView,
    /// The nodes of the named individuals, and an individual of each.
    named: Vec<u32>,
    name: HashMap<u32, IndividualId>,
    /// The named nodes behind a folded one.
    unfold: HashMap<u32, Vec<u32>>,
    /// `None`: not known, so that every class atom of a body may hold.
    classes: Option<HashMap<u32, HashSet<ClassId>>>,
    /// Over folded nodes.
    possible: Pairs,
    /// Over nodes of individuals.
    certain: Pairs,
}

/// The heads that no model of the rules like `view` may lack, as assertions: all it takes
/// between named individuals, except what only the engine can derive from them. `None` when a
/// body holds whose head is a contradiction, or the steps or the time run out.
fn violated(
    check: &RuleCheck,
    axioms: &RoleAxioms,
    view: &ModelView,
    ontology: &mut InternalOntology,
    steps: &mut Steps,
) -> Option<Vec<Axiom>> {
    let node = |i: IndividualId| view.individuals.get(i.index() as usize).copied();
    let mut name: HashMap<u32, IndividualId> = HashMap::new();
    let mut named = Vec::new();
    for &i in &check.named {
        let n = node(i)?;
        name.entry(n).or_insert_with(|| {
            named.push(n);
            i
        });
    }
    let of_individuals: HashSet<u32> = view.individuals.iter().copied().collect();
    // Constants of a rule and ends of an edge can be anonymous.
    for (i, &n) in (0..).zip(&view.individuals) {
        name.entry(n).or_insert_with(|| IndividualId::new(i));
    }
    let mut unfold: HashMap<u32, Vec<u32>> = HashMap::new();
    for &n in &named {
        unfold.entry(view.folded[n as usize]).or_default().push(n);
    }
    let fold = |n: u32| view.folded[n as usize];
    let possible = folded_pairs(axioms, view, steps)?;
    let certain = Pairs::new(
        axioms,
        of_individuals.iter().copied(),
        view.edges
            .iter()
            .copied()
            .filter(|(_, x, y)| of_individuals.contains(x) && of_individuals.contains(y)),
        steps,
    )?;
    let classes = of_individuals
        .iter()
        .map(|&n| (n, view.labels[n as usize].iter().copied().collect()))
        .collect();
    let mut reading = Reading {
        view,
        named,
        name,
        unfold,
        classes: Some(classes),
        possible,
        certain,
    };
    let mut out = Vec::new();
    loop {
        let mut heads: Vec<CheckHead> = Vec::new();
        for rule in &check.rules {
            reading.instances(rule, steps, &mut heads)?;
        }
        if heads.is_empty() {
            return Some(out);
        }
        let mut merged = false;
        for head in heads {
            // `instances` gives ground heads.
            let id = |t: CheckTerm| match t {
                CheckTerm::Ind(i) => i,
                CheckTerm::Var(_) => unreachable!("a ground head"),
            };
            match head {
                CheckHead::Never => return None,
                CheckHead::Class(c, t) => {
                    let individual = id(t);
                    let at = node(individual)?;
                    if reading.add_class(at, c) {
                        let class = ontology.concepts.atomic(c);
                        out.push(Axiom::ClassAssertion { class, individual });
                    }
                }
                CheckHead::Role(role, from, to) => {
                    let (subject, object) = (id(from), id(to));
                    let (x, y) = (node(subject)?, node(object)?);
                    if !reading.certain.has(role, x, y) {
                        reading.certain.add(axioms, vec![(role, x, y)], steps)?;
                        reading
                            .possible
                            .add(axioms, vec![(role, fold(x), fold(y))], steps)?;
                        out.push(Axiom::ObjectPropertyAssertion {
                            role: Role::Named(role),
                            subject,
                            object,
                        });
                    }
                }
                CheckHead::Same(a, b) => {
                    merged = true;
                    let same = Axiom::SameIndividual(vec![id(a), id(b)]);
                    if !out.contains(&same) {
                        out.push(same);
                    }
                }
            }
        }
        // Only the engine can merge two nodes.
        if merged {
            return Some(out);
        }
    }
}

impl Reading<'_> {
    fn has_class(&self, node: u32, class: ClassId) -> bool {
        let Some(classes) = &self.classes else {
            return true;
        };
        classes.get(&node).is_some_and(|cs| cs.contains(&class))
    }

    /// Whether that is new.
    fn add_class(&mut self, node: u32, class: ClassId) -> bool {
        let classes = self.classes.as_mut();
        classes.is_some_and(|cs| cs.entry(node).or_default().insert(class))
    }

    fn node(&self, t: CheckTerm, bound: &[Option<u32>]) -> Option<u32> {
        match t {
            CheckTerm::Var(v) => bound[v],
            CheckTerm::Ind(i) => self.view.individuals.get(i.index() as usize).copied(),
        }
    }

    /// Push the head of each instance of `rule` whose body may hold and whose head is not
    /// certain. `None` when the steps run out.
    fn instances(
        &self,
        rule: &CheckRule,
        steps: &mut Steps,
        out: &mut Vec<CheckHead>,
    ) -> Option<()> {
        self.extend(rule, &mut vec![None; rule.variables], steps, out)
    }

    /// Whether some body atom with all its terms bound does not hold.
    fn refuted(&self, rule: &CheckRule, bound: &[Option<u32>]) -> bool {
        let node = |t| self.node(t, bound);
        let fold = |n: u32| self.view.folded[n as usize];
        rule.classes
            .iter()
            .any(|&(c, t)| node(t).is_some_and(|n| !self.has_class(n, c)))
            || rule
                .differ
                .iter()
                .any(|&(a, b)| node(a).is_some() && node(a) == node(b))
            || rule.roles.iter().any(|&(r, s, o)| {
                matches!((node(s), node(o)), (Some(s), Some(o))
                    if !self.possible.has(r, fold(s), fold(o)))
            })
    }

    fn extend(
        &self,
        rule: &CheckRule,
        bound: &mut Vec<Option<u32>>,
        steps: &mut Steps,
        out: &mut Vec<CheckHead>,
    ) -> Option<()> {
        steps.take(1 + rule.roles.len() + rule.classes.len())?;
        if self.refuted(rule, bound) {
            return Some(());
        }
        // A neighbour of a bound term first, then a variable with a class, then any.
        let next = rule.roles.iter().find_map(|&(r, s, o)| {
            match (s, self.node(s, bound), o, self.node(o, bound)) {
                (_, Some(n), CheckTerm::Var(v), None) => Some((v, (r, false), n)),
                (CheckTerm::Var(v), None, _, Some(n)) => Some((v, (r, true), n)),
                _ => None,
            }
        });
        let (v, candidates): (usize, Vec<u32>) = if let Some((v, l, n)) = next {
            let ends = self.possible.from(l, self.view.folded[n as usize]);
            steps.take(ends.len())?;
            let named = ends.iter().filter_map(|e| self.unfold.get(e)).flatten();
            (v, named.copied().collect())
        } else {
            let open = |t: &CheckTerm| match *t {
                CheckTerm::Var(v) if bound[v].is_none() => Some(v),
                _ => None,
            };
            let in_class = rule.classes.iter().find_map(|(_, t)| open(t));
            let in_role = || rule.roles.iter().find_map(|(_, s, _)| open(s));
            let any = || bound.iter().position(Option::is_none);
            match in_class.or_else(in_role).or_else(any) {
                Some(v) => (v, self.named.clone()),
                None => return self.head(rule, bound, out),
            }
        };
        for n in candidates {
            bound[v] = Some(n);
            self.extend(rule, bound, steps, out)?;
        }
        bound[v] = None;
        Some(())
    }

    fn head(
        &self,
        rule: &CheckRule,
        bound: &[Option<u32>],
        out: &mut Vec<CheckHead>,
    ) -> Option<()> {
        let ground = |t| {
            let n = self.node(t, bound)?;
            Some((n, CheckTerm::Ind(self.name[&n])))
        };
        match rule.head {
            CheckHead::Never => out.push(CheckHead::Never),
            CheckHead::Class(c, t) => {
                let (n, t) = ground(t)?;
                if !self.has_class(n, c) {
                    out.push(CheckHead::Class(c, t));
                }
            }
            CheckHead::Role(role, from, to) => {
                let ((x, from), (y, to)) = (ground(from)?, ground(to)?);
                if !self.certain.has(role, x, y) {
                    out.push(CheckHead::Role(role, from, to));
                }
            }
            CheckHead::Same(a, b) => {
                let ((x, a), (y, b)) = (ground(a)?, ground(b)?);
                if x != y {
                    out.push(CheckHead::Same(a, b));
                }
            }
        }
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::{RoleAxioms, RulesLast, STEPS, Steps, rules_last, rules_last_query, share};
    use owl_dl_core::InternalOntology;
    use owl_dl_core::ontology::Axiom;
    use std::collections::HashSet;
    use std::time::{Duration, Instant};

    fn read(body: &str) -> InternalOntology {
        let mut text = body.to_owned();
        for v in ["x", "y", "z"] {
            text = text.replace(&format!("?{v}"), &format!("Variable(<urn:swrl:var#{v}>)"));
        }
        crate::tests::parse_internal_lib(&format!(
            "Prefix(:=<http://e/>) Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
             Ontology(<http://e/o>
             Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
             Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
             Declaration(ObjectProperty(:t)) Declaration(NamedIndividual(:a))
             Declaration(NamedIndividual(:b)) {text})"
        ))
    }

    fn verdict(body: &str) -> &'static str {
        let o = read(body);
        if !super::applies(&o) {
            return "not checked";
        }
        match rules_last(&o, None, None) {
            RulesLast::Consistent(_) => "consistent",
            RulesLast::Inconsistent => "inconsistent",
            RulesLast::Open => "open",
        }
    }

    const NO_T: &str = " DLSafeRule(Body(ObjectPropertyAtom(:t ?x ?y))
        Head(ClassAtom(owl:Nothing ?x)))";

    #[test]
    fn a_body_that_only_a_composed_role_satisfies_is_seen() {
        for role in [
            "SubObjectPropertyOf(:r :t) ObjectPropertyAssertion(:r :a :b)",
            "EquivalentObjectProperties(:r :t) ObjectPropertyAssertion(:r :a :b)",
            "InverseObjectProperties(:r :t) ObjectPropertyAssertion(:r :a :b)",
            "SubObjectPropertyOf(:r ObjectInverseOf(:t)) ObjectPropertyAssertion(:r :a :b)",
            "ReflexiveObjectProperty(:t) ClassAssertion(:A :a)",
            "SubClassOf(:A ObjectHasSelf(:t)) ClassAssertion(:A :a)",
            // Through elements without a name.
            "TransitiveObjectProperty(:t)
             ClassAssertion(ObjectSomeValuesFrom(:t ObjectHasValue(:t :b)) :a)",
            "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
             ClassAssertion(ObjectSomeValuesFrom(:r ObjectHasValue(:s :b)) :a)",
            // And through the copies that a blocked one stands for.
            "SubObjectPropertyOf(ObjectPropertyChain(:r :r :r :r :r :r :r :s) :t)
             SubClassOf(:A ObjectSomeValuesFrom(:r :A)) SubClassOf(:A :C)
             SubClassOf(:C ObjectSomeValuesFrom(:s ObjectOneOf(:b))) ClassAssertion(:A :a)",
        ] {
            assert_eq!(verdict(&format!("{role}{NO_T}")), "open", "{role}");
        }
        // The rule could fire (else it is left out), and need not.
        let may =
            "ClassAssertion(:B :a) ClassAssertion(ObjectUnionOf(:B ObjectHasValue(:t :b)) :a)";
        for role in [
            "SubObjectPropertyOf(:t :r) ObjectPropertyAssertion(:r :a :b)",
            // The end has no name.
            "ClassAssertion(ObjectSomeValuesFrom(:t :A) :a)",
        ] {
            assert_eq!(
                verdict(&format!("{may}{role}{NO_T}")),
                "consistent",
                "{role}"
            );
        }
    }

    #[test]
    fn a_class_expression_in_a_body_is_seen() {
        let rule = " DLSafeRule(Body(ClassAtom(ObjectSomeValuesFrom(:r :A) ?x))
            Head(ClassAtom(owl:Nothing ?x)))";
        let in_it = "ClassAssertion(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B)) :a)";
        assert_eq!(verdict(&format!("{in_it}{rule}")), "open");
        let not = "ClassAssertion(ObjectSomeValuesFrom(:r :B) :a)";
        assert_eq!(verdict(&format!("{not}{rule}")), "consistent");
    }

    #[test]
    fn a_missing_head_is_asserted_and_the_rest_follows() {
        let body = "ClassAssertion(:A :a) SubClassOf(:B :C)
            DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))
            DLSafeRule(Body(ClassAtom(:C ?x)) Head(ObjectPropertyAtom(:r ?x :b)))
            DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(SameIndividualAtom(?x ?y)))";
        assert_eq!(verdict(body), "consistent");
        // A clash after an assertion proves nothing here: the lowered rules decide.
        let clash = format!("{body} DifferentIndividuals(:a :b)");
        assert_eq!(verdict(&clash), "open");
        assert_eq!(
            verdict(
                "ClassAssertion(:A :a) ClassAssertion(owl:Nothing :a)
                     DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))"
            ),
            "inconsistent"
        );
    }

    #[test]
    fn a_role_head_has_to_be_certain() {
        // Of the two unnamed elements the later one may be blocked by the earlier one, as far
        // as the labels say, and `r∘s` would then reach `b` from the individual in `C`.
        for (whole, part) in [(":a", ":c"), (":c", ":a")] {
            let body = format!(
                "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)
                 ClassAssertion(ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A
                     ObjectSomeValuesFrom(:s ObjectOneOf(:b)))) {whole})
                 ClassAssertion(ObjectSomeValuesFrom(:r :A) {part}) ClassAssertion(:C {part})
                 ObjectPropertyDomain(:t :B) DisjointClasses(:B :C)
                 DLSafeRule(Body(ClassAtom(:C ?x)) Head(ObjectPropertyAtom(:t ?x :b)))"
            );
            assert_eq!(verdict(&body), "open", "{part}");
        }
    }

    #[test]
    fn a_class_query_finds_the_element_or_proves_that_there_is_none() {
        let o = read(
            "EquivalentClasses(:A ObjectOneOf(:a :b)) SubClassOf(:B ObjectHasValue(:s :a))
             ClassAssertion(:C :a) ObjectPropertyAssertion(:r :a :b)
             DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ClassAtom(:C ?y)))
             DLSafeRule(Body(ObjectPropertyAtom(:r ?x :b)) Head(ClassAtom(:B ?x)))",
        );
        let id = |c: &str| o.vocabulary.class_id(&format!("http://e/{c}"));
        let ask = |a, b| rules_last_query(&o, id(a), id(b), None);
        assert_eq!(ask("A", "B"), Some(true), "b need not be in B");
        // `A ⊑ C` holds, by the first rule.
        assert_ne!(ask("A", "C"), Some(true));
    }

    /// Seven unions in an antecedent are more alternatives than the clausifier writes out, so
    /// the wedge does not see that `a` and `b` are in `B`.
    #[test]
    fn a_wedge_that_left_out_an_axiom_answers_no_class_query() {
        let mut body = String::from(
            "EquivalentClasses(:A ObjectOneOf(:a :b)) ObjectPropertyAssertion(:r :a :b)
             ClassAssertion(:C :a) ClassAssertion(ObjectUnionOf(:C :B) :b)
             DLSafeRule(Body(ObjectPropertyAtom(:r ?x ?y)) Head(ClassAtom(:C ?y)))",
        );
        let ask = |body: &str| {
            let o = read(body);
            let id = |c: &str| o.vocabulary.class_id(&format!("http://e/{c}"));
            rules_last_query(&o, id("A"), id("B"), None)
        };
        assert_eq!(ask(&body), Some(true), "nothing puts them in B");
        let mut unions = String::new();
        for i in 0..7 {
            use std::fmt::Write as _;
            let _ = write!(unions, "ObjectUnionOf(:L{i} :R{i}) ");
            let _ = write!(body, " ClassAssertion(:L{i} :a) ClassAssertion(:L{i} :b)");
        }
        let more = format!("{body} SubClassOf(ObjectIntersectionOf({unions}) :B)");
        assert_eq!(ask(&more), None);
    }

    #[test]
    fn an_axiom_added_after_conversion_is_not_overlooked() {
        let mut o = read(
            "ClassAssertion(:A :a) ClassAssertion(:B :b)
             DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))",
        );
        assert!(matches!(
            rules_last(&o, None, None),
            RulesLast::Consistent(_)
        ));
        let id = |c: &str| {
            o.vocabulary
                .class_id(&format!("http://e/{c}"))
                .expect("used")
        };
        let (sub, sup) = (id("A"), id("B"));
        let sup = o.concepts.atomic(sup);
        let sup = o.concepts.not(sup);
        let sub = o.concepts.atomic(sub);
        o.axioms.push(Axiom::SubClassOf { sub, sup });
        assert!(matches!(rules_last(&o, None, None), RulesLast::Open));
    }

    /// #918: a data range that may need reasoning by cases leaves this route in place (the
    /// lowered rules have no limit); a count that the wedge skips does not (#344).
    #[test]
    fn data_values_are_left_to_the_usual_route_only_where_the_wedge_skips_a_count() {
        let rule = "ClassAssertion(:A :a) DLSafeRule(Body(ClassAtom(:A ?x) ClassAtom(:A ?y))
            Head(ObjectPropertyAtom(:r ?x ?y)))";
        let cases = "SubClassOf(:A DataSomeValuesFrom(:d DataOneOf(\"0\" \"1\")))
            SubClassOf(DataSomeValuesFrom(:d DataOneOf(\"1\" \"5\")) :B)";
        let o = read(&format!("{cases} {rule}"));
        assert!(crate::wedge_sat_only_case_split(&o));
        assert_eq!(verdict(&format!("{cases} {rule}")), "consistent");
        let count = "SubClassOf(:A DataMaxCardinality(1 :d DataOneOf(\"0\" \"1\")))";
        assert_eq!(verdict(&format!("{count} {rule}")), "not checked");
    }

    /// Their wedge runs in two tiers, and the usual route reports which of them decided.
    #[test]
    fn complex_disjointness_is_left_to_the_usual_route() {
        let rule =
            "ClassAssertion(:A :a) DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))";
        assert_eq!(verdict(rule), "consistent");
        assert_eq!(
            verdict(&format!(
                "{rule} DisjointUnion(:C :D ObjectSomeValuesFrom(:r :A))"
            )),
            "not checked"
        );
    }

    /// Classify and realize take their consistency from this check, and say so.
    #[test]
    fn the_pre_check_marks_what_it_trusts() {
        // `take_…` clears the thread's flag for the next case.
        let ask = |body: &str, capture: bool| {
            let o = read(body);
            let closure = owl_dl_saturation::saturate(&o);
            let _ = crate::take_consistency_trusted_wedge();
            let mut model = None;
            let inconsistent = crate::classify_inconsistency_precheck_capturing(
                &o,
                &closure,
                None,
                &mut None,
                capture.then_some(&mut model),
            );
            assert_eq!(model.is_some(), capture && !inconsistent);
            (inconsistent, crate::take_consistency_trusted_wedge())
        };
        let rule = "ClassAssertion(:A :a) ClassAssertion(ObjectUnionOf(:B :C) :b)
            DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))";
        assert_eq!(verdict(rule), "consistent");
        for capture in [false, true] {
            assert_eq!(ask(rule, capture), (false, true));
        }
        let clash = format!(
            "{rule} SubClassOf(:B ObjectComplementOf(:C)) SubClassOf(:C ObjectComplementOf(:C))
             ClassAssertion(ObjectComplementOf(:B) :b)"
        );
        assert_eq!(ask(&clash, false), (true, false));
    }

    #[test]
    fn a_check_out_of_time_says_nothing_and_leaves_time_for_the_rest() {
        let o = read(
            "ClassAssertion(:A :a) ClassAssertion(:B :a) ObjectPropertyAssertion(:r :a :b)
             DLSafeRule(Body(ClassAtom(:A ?x)) Head(ClassAtom(:B ?x)))",
        );
        let check = o.rule_check.as_ref().expect("a rule");
        let mut plain = (*check.ontology).clone();
        let roles = RoleAxioms::of(&plain, &check.rules, &HashSet::new());
        let now = Instant::now();
        let hour = now + Duration::from_secs(3600);
        let mut cache = crate::ConsistencyCache::build(&crate::wedge_input(&plain));
        let (_, model) = cache.decide_viewing(hour);
        let view = model.expect("a model").0;
        let mut ask = |deadline| {
            let steps = &mut Steps::new(STEPS, deadline);
            super::violated(check, &roles, &view, &mut plain, steps)
        };
        assert_eq!(ask(hour), Some(Vec::new()));
        assert_eq!(ask(now), None);
        // And later on, not at the start alone.
        let mut steps = Steps::new(STEPS, hour);
        assert_eq!(steps.take(super::TICK), Some(()));
        steps.deadline = now;
        assert_eq!(steps.take(1), None);

        let whole = Duration::from_secs(4);
        let before = Instant::now();
        let end = share(Some(before + whole));
        assert!(end <= before + whole / 2 + before.elapsed(), "half of it");
        assert!(end >= before + whole / 2);
    }
}
