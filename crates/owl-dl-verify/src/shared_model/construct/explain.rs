//! Which axioms the construction used on the way to a clash.
//!
//! The clashing classes are built once more by themselves, with the rule and the facts behind
//! every fact on record, and the clashes are followed back. The result only steers: a sound
//! reasoner has to find the classes unsatisfiable from these axioms, and "satisfiable" there
//! says nothing about the ontology. So it may be too large or too small.

use std::rc::Rc;

use hashbrown::{HashMap, HashSet};
use owl_dl_core::ontology::InternalOntology;

use super::super::Cost;
use super::super::automata::at;
use super::super::rules::NONE;
use super::{Build, STEPS_PER_LOOK, element_of, fact, relevance, small};

/// Steps of all walks together. On a chain of `n` classes that ends in a clash they take
/// about `n²`.
const MAX_WALK_STEPS: usize = 5_000_000;

/// What asked for an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Reason {
    Rule(u32),
    Axiom(u32),
}

/// Why facts and edges are there.
#[derive(Clone)]
pub(super) struct Trace {
    /// The rule that makes the next facts, or `NONE`.
    pub(super) by: u32,
    /// Per fact, the rule that made it and the facts it was made from: none for what an
    /// element starts with, its filler and what its creators tell it.
    pub(super) made: HashMap<u64, (u32, Vec<u64>)>,
    /// Per edge `(from, to)`, what asked for it.
    pub(super) asked: HashMap<(u32, u32), Vec<Reason>>,
}

impl Build<'_> {
    /// For each of `classes`, the axioms used on the way to a clash, sorted. None for those
    /// where they cannot be told within the limits.
    pub(super) fn explain(&self, ontology: &InternalOntology, classes: &[u32]) -> Vec<Vec<u32>> {
        if classes.is_empty() {
            return Vec::new();
        }
        let mut cost = Cost::default();
        let relevance = relevance(self.rules, classes, self.limits, &mut cost, true);
        let Ok(relevance) = relevance else {
            return Vec::new();
        };
        let mut b = Build::new(self.rules, self.limits, Some(Rc::new(relevance)));
        b.trace = Some(Box::new(Trace {
            by: NONE,
            made: HashMap::new(),
            asked: HashMap::new(),
        }));
        b.populate(ontology, classes, &[]);
        b.goal = small(classes.len());
        if b.run(&mut cost).is_err() {
            return Vec::new();
        }
        let trace = b.trace.take().expect("set above");
        let next = b.ways();
        let mut out = vec![Vec::new(); classes.len()];
        let mut left = MAX_WALK_STEPS;
        // The shortest ways first: they matter most if not all can be walked, because a class
        // that needs an empty one is empty too.
        let mut order: Vec<u32> = (0..small(classes.len())).collect();
        order.sort_by_key(|e| next.get(e).map_or(u32::MAX, |step| step.far));
        for e in order {
            let mut walk = Walk {
                built: &b,
                trace: &trace,
                axioms: HashSet::new(),
                seen: HashSet::new(),
                stack: Vec::new(),
                into: HashMap::new(),
                given: HashMap::new(),
                left,
            };
            let Some(axioms) = walk.run(e, &next) else {
                break;
            };
            out[e as usize] = axioms;
            left = walk.left;
        }
        out
    }

    /// The next step of a shortest way to a clash, from every element that leads to one.
    fn ways(&self) -> HashMap<u32, Step> {
        let mut next: HashMap<u32, Step> = HashMap::new();
        let mut reached = Vec::new();
        for &(rule, e) in &self.clashes {
            next.entry(e).or_insert_with(|| {
                reached.push(e);
                Step {
                    to: e,
                    rule,
                    far: 0,
                }
            });
        }
        let mut i = 0;
        while let Some(&y) = reached.get(i) {
            i += 1;
            let far = next[&y].far + 1;
            for &(_, x) in &self.creators[y as usize] {
                next.entry(x).or_insert_with(|| {
                    reached.push(x);
                    Step {
                        to: y,
                        rule: NONE,
                        far,
                    }
                });
            }
        }
        next
    }
}

/// A step towards a clash.
struct Step {
    /// A child, or the element itself if it clashes.
    to: u32,
    /// The rule that clashes, or `NONE`.
    rule: u32,
    /// The steps to come.
    far: u32,
}

struct Walk<'a> {
    built: &'a Build<'a>,
    trace: &'a Trace,
    axioms: HashSet<u32>,
    seen: HashSet<u64>,
    stack: Vec<u64>,
    /// Per element, where the edges into it that matter start.
    into: HashMap<u32, Vec<u32>>,
    /// Per element, what matters of the facts it started with.
    given: HashMap<u32, Vec<u32>>,
    /// Steps left for this walk and the next ones.
    left: usize,
}

impl Walk<'_> {
    /// The axioms on the way from `e` to a clash, sorted. `None`: out of steps or time.
    fn run(&mut self, e: u32, next: &HashMap<u32, Step>) -> Option<Vec<u32>> {
        self.pay(self.built.rules.role_axioms.len())?;
        self.axioms.extend(&self.built.rules.role_axioms);
        self.follow(e, next)?;
        while let Some(k) = self.stack.pop() {
            self.fact(k)?;
        }
        let mut axioms: Vec<u32> = self.axioms.drain().collect();
        axioms.sort_unstable();
        Some(axioms)
    }

    fn pay(&mut self, steps: usize) -> Option<()> {
        let looks = self.left / STEPS_PER_LOOK;
        self.left = self.left.checked_sub(steps)?;
        let look = self.left / STEPS_PER_LOOK != looks;
        (!look || !self.built.limits.expired()).then_some(())
    }

    /// The way from `e` to a clash, and why each step is there.
    fn follow(&mut self, mut e: u32, next: &HashMap<u32, Step>) -> Option<()> {
        while let Some(step) = next.get(&e) {
            if step.to == e {
                return self.rule(step.rule, e);
            }
            self.edge(e, step.to)?;
            e = step.to;
        }
        Some(())
    }

    fn rule(&mut self, i: u32, e: u32) -> Option<()> {
        let rule = &self.built.rules.list[i as usize];
        if rule.axiom != NONE {
            self.axioms.insert(rule.axiom);
        }
        self.stack.extend(rule.body.iter().map(|&b| fact(e, b)));
        self.pay(1 + rule.body.len())
    }

    fn fact(&mut self, k: u64) -> Option<()> {
        self.pay(1)?;
        if !self.seen.insert(k) {
            return Some(());
        }
        let e = element_of(k);
        if self.trace.asked.contains_key(&(e, e)) {
            self.edge(e, e)?;
        }
        let Some((by, from)) = self.trace.made.get(&k) else {
            return Some(());
        };
        if *by != NONE {
            let axiom = self.built.rules.list[*by as usize].axiom;
            self.axioms.extend((axiom != NONE).then_some(axiom));
        }
        for &c in from {
            self.stack.push(c);
            self.edge(e, element_of(c))?;
        }
        if from.is_empty() {
            let p = u32::try_from(k & u64::from(u32::MAX)).expect("the low half");
            self.given.entry(e).or_default().push(p);
            for x in self.into.get(&e).cloned().unwrap_or_default() {
                self.told(x, e, p)?;
            }
        }
        Some(())
    }

    /// The edge from `x` to `y` matters, if there is one.
    fn edge(&mut self, x: u32, y: u32) -> Option<()> {
        let Some(reasons) = self.trace.asked.get(&(x, y)) else {
            return Some(());
        };
        let into = self.into.entry(y).or_default();
        let (known, n) = (into.contains(&x), into.len());
        if !known {
            into.push(x);
        }
        self.pay(1 + n)?;
        if known {
            return Some(());
        }
        for &why in reasons {
            match why {
                Reason::Rule(i) => self.rule(i, x)?,
                Reason::Axiom(a) => {
                    self.axioms.insert(a);
                }
            }
        }
        for p in self.given.get(&y).cloned().unwrap_or_default() {
            self.told(x, y, p)?;
        }
        Some(())
    }

    /// `y` started with `p`: if `x` told it, by which fact.
    fn told(&mut self, x: u32, y: u32, p: u32) -> Option<()> {
        let rules = self.built.rules;
        let creators = &self.built.creators[y as usize];
        self.pay(creators.len())?;
        for &(letter, from) in creators {
            if from != x {
                continue;
            }
            self.pay(self.built.props[x as usize].len())?;
            let inverse = rules.automata.inverse[letter as usize];
            let sends = |&&q: &&u32| {
                at(&rules.back[q as usize], inverse)
                    .iter()
                    .any(|z| z.1 == p)
            };
            if let Some(&q) = self.built.props[x as usize].iter().find(sends) {
                self.stack.push(fact(x, q));
            }
        }
        Some(())
    }
}
