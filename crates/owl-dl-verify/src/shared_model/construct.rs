//! The construction: one finite candidate interpretation for all classes at once.
//!
//! An element stands for a *context*: a filler prop, plus the facts its creator tells it
//! through the connecting edge (what inverses, transitivity and chains carry). Creators that
//! would tell a filler the same facts share the element; this is what keeps the structure
//! small. If a creator learns more, it moves on to another child. What a child tells its
//! creator stays true, so without choices and counting the labels are exactly the entailed
//! ones.
//!
//! - Told facts that the filler has anyway, or that no rule can turn into anything in an
//!   over-approximation of all contexts ([`relevance`]), are left out of the key.
//! - Alternatives (`⊔`) are chosen where needed, avoiding immediate clashes. Clashes are
//!   traced to the choices behind them, which are then avoided in another round.
//! - Successors that a functional role forces together are merged; `≥n` makes `n` copies.
//!
//! - Before that, every filler gets one element that is told nothing. What it learns holds in
//!   every context, and contexts that start with it change their minds less often.
//!
//! None of this is proved, and a clash found here is not a proof of unsatisfiability: the
//! result is a [`Candidate`] for the checker, and classes that clash are only leads.
//!
//! Hash maps are used for lookup only, never iterated where the order could show, so equal
//! input gives equal output.

use std::collections::VecDeque;
use std::rc::Rc;

use hashbrown::{HashMap, HashSet};
use owl_dl_core::convert::ANON_IRI_PREFIX;
use owl_dl_core::ir::RoleId;
use owl_dl_core::ontology::InternalOntology;

use super::automata::{Signed, at};
use super::checker::{Candidate, Edge};
use super::rules::{Head, NONE, Rules};
use super::{Cost, GaveUp, Limits};
use explain::{Reason, Trace};

mod explain;

/// Tags in the high bits of fillers and key entries; props stay below `MAX_PROPS`.
const JOINT: u32 = 1 << 30;
const PARENT: u32 = 1 << 30;
const LETTER: u32 = 1 << 31;
/// Elements stay below the tags too.
const MAX_ELEMENTS: usize = (1 << 26) - 1;
/// Private copies below an inverse-functional role: how deep, and copies of `≥n`.
const MAX_PRIVATE: u8 = 3;
const MAX_COPIES: u32 = 1_000;
/// Steps to share successors under one at-most bound, and in one round of choices. Beyond
/// these nothing is shared: what comes of it is one certificate, and others need the time.
const MAX_SHARING: usize = 100_000;
const MAX_SHARING_PER_ROUND: usize = 20_000_000;

fn fact(e: u32, p: u32) -> u64 {
    u64::from(e) << 32 | u64::from(p)
}

fn element_of(fact: u64) -> u32 {
    u32::try_from(fact >> 32).expect("the high half")
}

fn small(n: usize) -> u32 {
    u32::try_from(n).expect("bounded far below u32::MAX")
}

const EMPTY: u64 = u64::MAX;

/// An open-addressing set of keys (never `u64::MAX`).
#[derive(Clone, Default)]
struct Table {
    slots: Vec<u64>,
    len: usize,
}

impl Table {
    /// The slot that holds `key`, or the free one where it belongs. Keys are packed pairs
    /// from small ranges: one multiplication would lay them out in long runs.
    fn slot(&self, key: u64) -> usize {
        const MIX: u64 = 0xd6e8_feb8_6659_fd93;
        let mixed = (key ^ (key >> 32)).wrapping_mul(MIX);
        let mixed = (mixed ^ (mixed >> 32)).wrapping_mul(MIX);
        let shift = 64 - self.slots.len().trailing_zeros();
        let mut i = usize::try_from(mixed >> shift).expect("a table index");
        while self.slots[i] != key && self.slots[i] != EMPTY {
            i = (i + 1) & (self.slots.len() - 1);
        }
        i
    }

    fn has(&self, key: u64) -> bool {
        self.len > 0 && self.slots[self.slot(key)] == key
    }

    fn add(&mut self, key: u64) -> bool {
        if self.len * 5 >= self.slots.len() * 3 {
            let wider = vec![EMPTY; (self.slots.len() * 2).max(1 << 10)];
            for k in std::mem::replace(&mut self.slots, wider) {
                if k != EMPTY {
                    let i = self.slot(k);
                    self.slots[i] = k;
                }
            }
        }
        let i = self.slot(key);
        let new = self.slots[i] == EMPTY;
        if new {
            self.slots[i] = key;
            self.len += 1;
        }
        new
    }

    /// Bytes in use while it grows the next time (old and new slots together).
    fn bytes(&self) -> usize {
        self.slots.len() * 8 * 3
    }
}

/// A set with a frozen part that clones share.
#[derive(Clone, Default)]
struct Layered {
    frozen: Rc<Table>,
    own: Table,
}

impl Layered {
    fn has(&self, key: u64) -> bool {
        self.own.has(key) || self.frozen.has(key)
    }

    fn add(&mut self, key: u64) -> bool {
        !self.frozen.has(key) && self.own.add(key)
    }

    fn freeze(&mut self) {
        debug_assert_eq!(self.frozen.len, 0);
        self.frozen = Rc::new(std::mem::take(&mut self.own));
    }

    fn len(&self) -> usize {
        self.frozen.len + self.own.len
    }

    fn bytes(&self) -> usize {
        // A frozen table does not grow any more.
        self.frozen.slots.len() * 8 + self.own.bytes()
    }
}

/// The neighbours of an element that hear its markers over one letter.
#[derive(Clone)]
struct Listeners {
    letter: u32,
    elements: Vec<u32>,
    /// The markers sent so far. Each comes from one prop only, because the automata are
    /// deterministic; it is here twice if the group was new when that prop was waiting.
    sent: Vec<u32>,
}

fn listeners(groups: &mut Vec<Listeners>, letter: u32) -> (&mut Listeners, bool) {
    let (i, new) = match groups.binary_search_by_key(&letter, |g| g.letter) {
        Ok(i) => (i, false),
        Err(i) => {
            groups.insert(
                i,
                Listeners {
                    letter,
                    elements: Vec::new(),
                    sent: Vec::new(),
                },
            );
            (i, true)
        }
    };
    (&mut groups[i], new)
}

/// Rough heap bytes of an element beyond its facts and links, and of a link.
const ELEMENT_BYTES: usize = 320;
const LINK_BYTES: usize = 40;

/// Facts derived before the first look at the clock.
const FACTS_WITHOUT_CLOCK: usize = 1_000;
/// Steps between two looks at the limits.
const STEPS_PER_LOOK: usize = 4_096;

/// A way to make the choices. No way is best for every class, so several are tried.
#[derive(Clone, Copy, Debug)]
pub(super) struct Way {
    /// Take the alternatives in reverse order.
    pub(super) reverse: bool,
    /// Begin this many places further on among the alternatives that are classes: the two
    /// orders begin with the first and the last, never with one between them.
    pub(super) shift: usize,
    /// Look at at-most bounds: prefer them to other alternatives, avoid alternatives that break
    /// one, and let successors be shared where there are too many.
    pub(super) bounds: bool,
}

impl Default for Way {
    fn default() -> Self {
        Self {
            reverse: false,
            shift: 0,
            bounds: true,
        }
    }
}

impl Way {
    /// What makes each alternative hold, in the order to try them.
    fn order(self, rules: &Rules, options: &[(u32, u32)]) -> Vec<u32> {
        let mut wanted: Vec<u32> = options.iter().map(|o| o.1).collect();
        if self.reverse {
            wanted.reverse();
        }
        // An at-most bound adds nothing to the element. The alternative to it in a definition
        // by `=n`, `≥n+1`, makes successors, and these can make the element fit other
        // definitions. Plain classes last: a new subexpression commits to less.
        wanted.sort_by_key(|&p| {
            if p < rules.top {
                2
            } else {
                u8::from(!(self.bounds && rules.bounds.contains_key(&p)))
            }
        });
        let classes = wanted.partition_point(|&p| p >= rules.top);
        let classes = &mut wanted[classes..];
        if !classes.is_empty() {
            classes.rotate_left(self.shift % classes.len());
        }
        wanted
    }
}

/// What limits both phases.
fn within(limits: &Limits, elements: usize, facts: usize, bytes: usize) -> Result<(), GaveUp> {
    // Below that a construction takes no time, and the checker looks at the clock itself.
    if facts >= FACTS_WITHOUT_CLOCK && limits.expired() {
        Err(GaveUp::Deadline)
    } else if elements > limits.max_contexts.min(MAX_ELEMENTS) {
        Err(GaveUp::Contexts)
    } else if facts > limits.max_facts {
        Err(GaveUp::Facts)
    } else if bytes > limits.max_bytes {
        Err(GaveUp::Bytes)
    } else {
        Ok(())
    }
}

/// Rounds of choices without an improvement before [`Constructor::build`] settles.
const MAX_WORSE: usize = 2;

/// The told facts worth telling, per (filler, letter).
struct Relevance {
    facts: Table,
    /// For a trace, everything the over-approximation has: it leaves out what a functional
    /// role adds to a creator, and that is kept.
    all: Option<Table>,
    contexts: HashMap<(u32, u32), u32>,
}

/// The over-approximation behind [`Relevance`]: one element per (filler, letter of the
/// incoming edge), every alternative taken. Its labels contain those of every context.
struct Merged<'a> {
    rules: &'a Rules,
    facts: Table,
    sent: usize,
    props: Vec<Vec<u32>>,
    fillers: Vec<u32>,
    contexts: HashMap<(u32, u32), u32>,
    groups: Vec<Vec<Listeners>>,
    edges: HashSet<(u32, u32, u32)>,
    /// Steps out of an element: `(letter, target)`.
    steps: Vec<Vec<(u32, u32)>>,
    queue: Vec<(u32, u32)>,
}

impl Merged<'_> {
    fn element(&mut self, filler: u32, letter: u32) -> u32 {
        if let Some(&e) = self.contexts.get(&(filler, letter)) {
            return e;
        }
        let e = small(self.props.len());
        self.contexts.insert((filler, letter), e);
        self.props.push(Vec::new());
        self.fillers.push(filler);
        self.groups.push(Vec::new());
        self.steps.push(Vec::new());
        self.add(e, self.rules.top);
        self.add(e, filler);
        e
    }

    fn add(&mut self, e: u32, p: u32) {
        if self.facts.add(fact(e, p)) {
            self.props[e as usize].push(p);
            self.queue.push((e, p));
        }
    }

    fn edge(&mut self, letter: u32, x: u32, y: u32) {
        let inverse = self.rules.automata.inverse[letter as usize];
        for (a, x, y) in [(letter, x, y), (inverse, y, x)] {
            if !self.edges.insert((a, x, y)) {
                continue;
            }
            self.steps[x as usize].push((a, y));
            let (group, new) = listeners(&mut self.groups[y as usize], a);
            group.elements.push(x);
            if new {
                group.sent = self.rules.sent(&self.props[y as usize], a);
            }
            for m in group.sent.clone() {
                self.add(x, m);
            }
        }
        if x == y {
            self.add_loops(letter, x);
        }
    }

    fn add_loops(&mut self, letter: u32, x: u32) {
        let rules = self.rules;
        let inverse = rules.automata.inverse[letter as usize];
        for &(c, p) in &rules.loops {
            if rules.role_below(letter, c) || rules.role_below(inverse, c) {
                self.add(x, p);
            }
        }
    }

    fn bytes(&self) -> usize {
        self.facts.bytes()
            + 6 * (self.facts.len + self.sent)
            + ELEMENT_BYTES * self.props.len()
            + 2 * LINK_BYTES * self.edges.len()
    }

    fn run(&mut self, limits: &Limits, cost: &mut Cost) -> Result<(), GaveUp> {
        let rules = self.rules;
        let mut steps = 0;
        while let Some((e, p)) = self.queue.pop() {
            steps += 1 + rules.with_body[p as usize].len();
            if steps >= STEPS_PER_LOOK {
                steps = 0;
                cost.peak_bytes = cost.peak_bytes.max(self.bytes());
                // The structure itself becomes several times as large.
                within(limits, self.props.len(), 3 * self.facts.len, self.bytes())?;
            }
            for &m in &rules.starts[p as usize] {
                self.add(e, m);
            }
            let mut groups = std::mem::take(&mut self.groups[e as usize]);
            for group in &mut groups {
                for &(_, m) in at(&rules.back[p as usize], group.letter) {
                    group.sent.push(m);
                    self.sent += 1;
                    steps += group.elements.len();
                    for &x in &group.elements {
                        self.add(x, m);
                    }
                }
            }
            self.groups[e as usize] = groups;
            for &i in &rules.with_body[p as usize] {
                let rule = &rules.list[i as usize];
                if !rule
                    .body
                    .iter()
                    .all(|&b| b == p || self.facts.has(fact(e, b)))
                {
                    continue;
                }
                match &rule.head {
                    Head::Prop(h) => self.add(e, *h),
                    Head::Clash => {}
                    Head::Edge(r, f, _) => {
                        let a = rules.automata.of(*r);
                        let y = self.element(*f, a);
                        self.edge(a, e, y);
                    }
                    Head::Loop(r) => self.edge(rules.automata.of(*r), e, e),
                    Head::Choice(v) => {
                        for &(_, wanted) in v {
                            self.add(e, wanted);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Backwards from the facts that take part in a clash, a successor, a choice, or a class
    /// the filler does not have by itself. With `for_clashes`: from clashes only, and from
    /// there to the successors that matter for one.
    fn relevant(mut self, limits: &Limits, for_clashes: bool) -> Result<Relevance, GaveUp> {
        let rules = self.rules;
        let mut steps = 0;
        let mut look = |n: usize| {
            steps += n;
            if steps < STEPS_PER_LOOK {
                return Ok(());
            }
            steps = 0;
            within(limits, 0, self.facts.len, 0)
        };
        for steps in &mut self.steps {
            steps.sort_unstable();
        }
        let mut makes: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, rule) in (0u32..).zip(&rules.list) {
            if let Head::Prop(h) = rule.head
                && h != rules.top
            {
                makes.entry(h).or_default().push(i);
            }
        }
        // The same by head and first body prop, for heads that many rules make.
        let mut makes_from: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (&h, list) in &makes {
            for &i in list {
                if let Some(&first) = rules.list[i as usize].body.first() {
                    makes_from.entry((h, first)).or_default().push(i);
                }
            }
        }
        let mut started_by: HashMap<u32, Vec<u32>> = HashMap::new();
        for (p, markers) in (0u32..).zip(&rules.starts) {
            for &m in markers {
                started_by.entry(m).or_default().push(p);
            }
        }
        let mut relevant = Table::default();
        let mut queue: Vec<(u32, u32)> = Vec::new();
        let mut mark = |e: u32, p: u32, queue: &mut Vec<(u32, u32)>| {
            if relevant.add(fact(e, p)) {
                queue.push((e, p));
            }
        };
        // Whether rule `i` fires at `e`, where `p` is known to hold.
        let fires = |e: u32, i: u32, p: u32| {
            let body = &rules.list[i as usize].body;
            body.iter().all(|&b| b == p || self.facts.has(fact(e, b)))
        };
        let can_merge = |r: Signed| {
            let a = rules.automata.of(r);
            rules.functional.iter().any(|&f| rules.role_below(a, f))
        };
        for (e, props) in (0u32..).zip(&self.props) {
            let filler = self.fillers[e as usize];
            for &p in props {
                look(1 + rules.with_body[p as usize].len())?;
                let useful = |&&i: &&u32| match rules.list[i as usize].head {
                    Head::Prop(h) => {
                        !for_clashes && h < rules.top && !rules.below(filler, h) && fires(e, i, p)
                    }
                    // Successors that a functional role can merge matter together.
                    Head::Edge(r, ..) if for_clashes && !can_merge(r) => false,
                    Head::Choice(_) if for_clashes => false,
                    Head::Edge(..) | Head::Loop(_) | Head::Clash | Head::Choice(_) => {
                        fires(e, i, p)
                    }
                };
                if rules.with_body[p as usize].iter().any(|i| useful(&i)) {
                    mark(e, p, &mut queue);
                }
                // Whether an alternative holds already is read off these.
                for &i in &rules.with_body[p as usize] {
                    if let Head::Choice(options) = &rules.list[i as usize].head
                        && !for_clashes
                        && fires(e, i, p)
                    {
                        for &(shown, _) in options {
                            if shown != NONE && self.facts.has(fact(e, shown)) {
                                mark(e, shown, &mut queue);
                            }
                        }
                    }
                }
            }
        }
        // The rules that ask for a successor, by what they ask for.
        let mut asks: HashMap<(u32, u32), Vec<u32>> = HashMap::new();
        for (i, rule) in (0u32..).zip(&rules.list) {
            if let Head::Edge(r, f, _) = rule.head {
                asks.entry((f, rules.automata.of(r))).or_default().push(i);
            }
        }
        let mut contexts = vec![NONE; self.props.len()];
        for (&(_, letter), &e) in &self.contexts {
            contexts[e as usize] = letter;
        }
        let mut matters = vec![!for_clashes; self.props.len()];
        while let Some((e, h)) = queue.pop() {
            let letter = contexts[e as usize];
            if !std::mem::replace(&mut matters[e as usize], true) && letter != NONE {
                let back = rules.automata.inverse[letter as usize];
                let asks = asks.get(&(self.fillers[e as usize], letter));
                for &(_, x) in at(&self.steps[e as usize], back) {
                    look(1)?;
                    for &i in asks.into_iter().flatten() {
                        if fires(x, i, NONE) {
                            for &b in &rules.list[i as usize].body {
                                mark(x, b, &mut queue);
                            }
                        }
                    }
                }
            }
            let mut made_by = |i: u32, p: u32| {
                if fires(e, i, p) {
                    for &b in &rules.list[i as usize].body {
                        mark(e, b, &mut queue);
                    }
                }
            };
            let list = makes.get(&h).map_or(&[][..], Vec::as_slice);
            let props = &self.props[e as usize];
            look(1 + list.len().min(props.len()))?;
            if list.len() > props.len() {
                for &p in props {
                    for &i in makes_from.get(&(h, p)).into_iter().flatten() {
                        made_by(i, p);
                    }
                }
            } else {
                for &i in list {
                    made_by(i, NONE);
                }
            }
            for &p in started_by.get(&h).into_iter().flatten() {
                if self.facts.has(fact(e, p)) {
                    mark(e, p, &mut queue);
                }
            }
            let (state, filler) = rules.marker_of[h as usize];
            if state == NONE {
                continue;
            }
            for &(l, q) in &rules.automata.next[state as usize] {
                let m = rules.markers[&(q, filler)];
                for &(_, y) in at(&self.steps[e as usize], l) {
                    if self.facts.has(fact(y, m)) {
                        mark(y, m, &mut queue);
                    }
                }
            }
        }
        let bytes = self.bytes() + relevant.bytes();
        within(limits, 0, 0, bytes)?;
        Ok(Relevance {
            facts: relevant,
            all: for_clashes.then_some(self.facts),
            contexts: self.contexts,
        })
    }
}

#[derive(Clone)]
struct Request {
    role: Signed,
    filler: u32,
    count: u32,
    /// The rule that asked first.
    rule: u32,
    children: Vec<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Choice {
    rule: u32,
    /// A root or early element itself, or the filler of a later one.
    place: u32,
    picked: u32,
}

/// The structure under construction. Cloned once the rules without choices are exhausted, so
/// that every round of choices starts from there.
#[derive(Clone)]
struct Build<'a> {
    rules: &'a Rules,
    limits: &'a Limits,
    relevance: Option<Rc<Relevance>>,
    way: Way,
    facts: Layered,
    sent: usize,
    props: Vec<Vec<u32>>,
    /// Steps into an element: `(letter, source)`.
    creators: Vec<Vec<(u32, u32)>>,
    groups: Vec<Vec<Listeners>>,
    requests: Vec<Vec<Request>>,
    fillers: Vec<u32>,
    /// The element of the over-approximation that covers this one, or `NONE`.
    covers: Vec<u32>,
    private: Vec<u8>,
    contexts: HashMap<(u32, u32, u32), u32>,
    /// Interned sets of told facts.
    keys: HashMap<Rc<[u32]>, u32>,
    key_items: usize,
    /// Merged fillers.
    joints: Vec<Rc<[u32]>>,
    joint_index: HashMap<Rc<[u32]>, u32>,
    links: usize,
    fixed: Vec<(u32, Signed, u32)>,
    loops: Vec<(Signed, u32)>,
    queue: Vec<(u32, u32)>,
    dirty: Vec<bool>,
    dirty_queue: VecDeque<u32>,
    clashes: Vec<(u32, u32)>,
    choices: Vec<(u32, u32)>,
    /// Steps since the last look at the limits.
    steps: usize,
    /// Steps spent on sharing successors.
    sharing: usize,
    roots: u32,
    /// Whether children are made without anything told: what they say then holds in every
    /// context, and creators that know it change their minds less often.
    alone: bool,
    /// Elements before this one that are no roots were made that way, and are done.
    done: u32,
    /// Whether the rules without choices are exhausted; causes are kept from then on.
    choosing: bool,
    /// Elements made before.
    early: u32,
    /// Roots, and what they need, that clash without any choice.
    dead: Rc<HashSet<u32>>,
    avoid: Rc<HashSet<Choice>>,
    picked: HashMap<u64, Choice>,
    cause: Vec<u64>,
    /// Per fact, where its causes start in `causes` (the first entry is their number).
    why: HashMap<u64, usize>,
    causes: Vec<u64>,
    /// Where the current cause is in `causes`, once a fact has it.
    cause_at: Option<usize>,
    /// Stop once this many of the first roots lead to a clash; 0: never.
    goal: u32,
    looks: usize,
    /// The number of looks at which the goal is tested next.
    next_goal: usize,
    /// Why facts and edges are there, for [`Constructor::explain`].
    trace: Option<Box<Trace>>,
}

impl<'a> Build<'a> {
    fn new(rules: &'a Rules, limits: &'a Limits, relevance: Option<Rc<Relevance>>) -> Self {
        Self {
            rules,
            limits,
            relevance,
            way: Way::default(),
            facts: Layered::default(),
            sent: 0,
            props: Vec::new(),
            creators: Vec::new(),
            groups: Vec::new(),
            requests: Vec::new(),
            fillers: Vec::new(),
            covers: Vec::new(),
            private: Vec::new(),
            contexts: HashMap::new(),
            keys: HashMap::new(),
            key_items: 0,
            joints: Vec::new(),
            joint_index: HashMap::new(),
            links: 0,
            fixed: Vec::new(),
            loops: Vec::new(),
            queue: Vec::new(),
            dirty: Vec::new(),
            dirty_queue: VecDeque::new(),
            clashes: Vec::new(),
            choices: Vec::new(),
            steps: 0,
            sharing: 0,
            roots: 0,
            alone: false,
            done: 0,
            choosing: false,
            early: 0,
            dead: Rc::default(),
            avoid: Rc::default(),
            picked: HashMap::new(),
            cause: Vec::new(),
            why: HashMap::new(),
            causes: Vec::new(),
            cause_at: None,
            goal: 0,
            looks: 0,
            next_goal: 0,
            trace: None,
        }
    }

    /// Make an element for each of `classes`, in this order, and for each individual, whose
    /// names and elements are returned.
    fn populate(
        &mut self,
        ontology: &InternalOntology,
        classes: &[u32],
        names: &[String],
    ) -> Vec<(String, u32)> {
        let rules = self.rules;
        for &c in classes {
            self.element(c, 0, &[]);
        }
        let mut element_of: HashMap<u32, u32> = HashMap::new();
        let mut individuals = Vec::new();
        for (&i, &p) in &rules.individuals {
            let e = self.element(p, 0, &[]);
            element_of.insert(i, e);
            let id = owl_dl_core::ir::IndividualId::new(i);
            let iri = ontology.vocabulary.individual_iri(id);
            // The checker's name for an anonymous individual is `_:` and its label.
            let name = iri.strip_prefix(ANON_IRI_PREFIX);
            let name = name.map_or_else(|| iri.to_owned(), |label| format!("_:{label}"));
            individuals.push((name, e));
        }
        // A name that conversion does not know occurs in a rule only. One element serves all
        // of them, different ones or not: the checker judges.
        let known: HashSet<String> = individuals
            .iter()
            .map(|z: &(String, u32)| z.0.clone())
            .collect();
        let mut unknown = names.to_vec();
        unknown.retain(|name| !known.contains(name));
        if !unknown.is_empty() {
            let e = self.element(rules.top, MAX_COPIES, &[]);
            individuals.extend(unknown.into_iter().map(|name| (name, e)));
        }
        self.roots = small(self.props.len());
        for &(x, role, y, axiom) in &rules.assertions {
            let (x, y) = (element_of[&x], element_of[&y]);
            let a = rules.automata.of(role);
            self.fixed.push((x, role, y));
            self.asked(x, y, Reason::Axiom(axiom));
            self.asked(y, x, Reason::Axiom(axiom));
            self.link(a, x, y);
            self.link(rules.automata.inverse[a as usize], y, x);
        }
        individuals
    }

    fn has(&self, e: u32, p: u32) -> bool {
        self.facts.has(fact(e, p))
    }

    /// Whether `p` can be left out at `e`, because nothing ever comes of it there.
    fn idle(&self, e: u32, p: u32) -> bool {
        let cover = self.covers[e as usize];
        cover != NONE
            // A trace is after clashes only, and its table too.
            && (self.trace.is_some() || self.rules.marker_of[p as usize].0 != NONE)
            && self
                .relevance
                .as_ref()
                .is_some_and(|r| {
                    let known = r.all.as_ref().is_none_or(|all| all.has(fact(cover, p)));
                    known && !r.facts.has(fact(cover, p))
                })
    }

    fn add(&mut self, e: u32, p: u32) {
        if self.roots <= e && e < self.done {
            return;
        }
        if !self.idle(e, p) && self.facts.add(fact(e, p)) {
            if self.choosing {
                // One entry for all facts with this cause: what a child is told has the same
                // long list of causes for every fact.
                let at = *self.cause_at.get_or_insert_with(|| {
                    let at = self.causes.len();
                    self.causes.push(self.cause.len() as u64);
                    self.causes.extend(&self.cause);
                    at
                });
                self.why.insert(fact(e, p), at);
            }
            if let Some(trace) = &mut self.trace {
                let made = (trace.by, self.cause.clone());
                trace.made.insert(fact(e, p), made);
            }
            self.props[e as usize].push(p);
            self.queue.push((e, p));
        }
    }

    /// The facts added next follow by rule `by` (or `NONE`) from these.
    fn because(&mut self, by: u32, facts: impl Iterator<Item = u64>) {
        self.cause.clear();
        self.cause_at = None;
        if self.choosing || self.trace.is_some() {
            self.cause.extend(facts);
        }
        if let Some(trace) = &mut self.trace {
            trace.by = by;
        }
    }

    fn asked(&mut self, x: u32, y: u32, why: Reason) {
        if let Some(trace) = &mut self.trace {
            trace.asked.entry((x, y)).or_default().push(why);
        }
    }

    /// Estimated heap bytes, with the copy kept for the next round of choices.
    fn bytes(&self) -> usize {
        let shared = self.facts.bytes();
        let cloned = 6 * (self.facts.len() + self.sent)
            + ELEMENT_BYTES * self.props.len()
            + LINK_BYTES * self.links
            + 8 * self.key_items;
        let causes = 40 * self.why.len() + 12 * self.causes.len();
        let relevance = self
            .relevance
            .as_ref()
            .map_or(0, |r| r.facts.slots.len() * 8);
        shared + 2 * cloned + causes + relevance
    }

    /// Count `n` steps, and look at the limits every so often.
    fn look(&mut self, n: usize) -> Result<(), GaveUp> {
        self.steps += n;
        if self.steps < STEPS_PER_LOOK {
            return Ok(());
        }
        self.steps = 0;
        self.within_limits()
    }

    fn within_limits(&self) -> Result<(), GaveUp> {
        within(
            self.limits,
            self.props.len(),
            self.facts.len(),
            self.bytes(),
        )
    }

    fn element(&mut self, filler: u32, copy: u32, key: &[u32]) -> u32 {
        let id = if let Some(&id) = self.keys.get(key) {
            id
        } else {
            let id = small(self.keys.len());
            self.keys.insert(Rc::from(key), id);
            self.key_items += key.len();
            id
        };
        if let Some(&e) = self.contexts.get(&(filler, copy, id)) {
            return e;
        }
        let e = small(self.props.len());
        self.contexts.insert((filler, copy, id), e);
        let private = key
            .iter()
            .find(|&&k| k & (LETTER | PARENT) == PARENT)
            .map_or(0, |&k| self.private[(k ^ PARENT) as usize] + 1);
        self.private.push(private);
        self.props.push(Vec::new());
        self.creators.push(Vec::new());
        self.groups.push(Vec::new());
        self.requests.push(Vec::new());
        self.dirty.push(false);
        self.fillers.push(filler);
        let mut letters = key.iter().filter(|&k| k & LETTER != 0);
        let letter = letters.next().map_or(NONE, |k| k ^ LETTER);
        let cover = match &self.relevance {
            Some(r) if letters.next().is_none() => r.contexts.get(&(filler, letter)).copied(),
            _ => None,
        };
        self.covers.push(cover.unwrap_or(NONE));
        self.add(e, self.rules.top);
        if filler < self.rules.top && self.trace.is_none() {
            // The way to a known superclass may be idle.
            for &d in &self.rules.rows[filler as usize] {
                self.add(e, d);
            }
        }
        if !self.alone
            && self.trace.is_none()
            && let Some(&id) = self.keys.get(&[][..])
            && let Some(&general) = self.contexts.get(&(filler, 0, id))
            && general != e
        {
            // These hold in every context. By number: a root may be learning still.
            for i in 0..self.props[general as usize].len() {
                self.add(e, self.props[general as usize][i]);
            }
        }
        if filler & JOINT == 0 {
            self.add(e, filler);
        } else {
            for &p in self.joints[(filler ^ JOINT) as usize].clone().iter() {
                self.add(e, p);
            }
        }
        for &k in key {
            if k & (LETTER | PARENT) == 0 {
                self.add(e, k);
            }
        }
        e
    }

    /// `x -letter-> y`: what `y` knows goes back to `x`.
    fn link(&mut self, letter: u32, x: u32, y: u32) {
        let rules = self.rules;
        self.links += 1;
        self.creators[y as usize].push((letter, x));
        let (group, new) = listeners(&mut self.groups[y as usize], letter);
        group.elements.push(x);
        if new {
            group.sent = rules.sent(&self.props[y as usize], letter);
        }
        if !self.choosing && self.trace.is_none() {
            for m in group.sent.clone() {
                self.add(x, m);
            }
            return;
        }
        self.because(NONE, std::iter::once(fact(y, rules.top)));
        for &m in &rules.implied[letter as usize] {
            self.add(x, m);
        }
        for p in self.props[y as usize].clone() {
            self.because(NONE, std::iter::once(fact(y, p)));
            for &(_, m) in at(&rules.back[p as usize], letter) {
                self.add(x, m);
            }
        }
    }

    fn touch(&mut self, e: u32) {
        if !std::mem::replace(&mut self.dirty[e as usize], true) {
            self.dirty_queue.push_back(e);
        }
    }

    /// Apply the rules until nothing is left to do, or, the first time, until only choices
    /// are.
    fn run(&mut self, cost: &mut Cost) -> Result<(), GaveUp> {
        loop {
            self.steps += 1;
            if self.steps >= STEPS_PER_LOOK {
                self.steps = 0;
                cost.peak_bytes = cost.peak_bytes.max(self.bytes());
                self.within_limits()?;
                if self.reached() {
                    return Ok(());
                }
            }
            if let Some((e, p)) = self.queue.pop() {
                self.consequences(e, p);
            } else if let Some(e) = self.dirty_queue.pop_front() {
                self.dirty[e as usize] = false;
                self.serve(e)?;
            } else if !self.choosing || !self.choose() {
                cost.peak_bytes = cost.peak_bytes.max(self.bytes());
                return self.within_limits();
            }
        }
    }

    fn consequences(&mut self, e: u32, p: u32) {
        let rules = self.rules;
        self.because(NONE, std::iter::once(fact(e, p)));
        for &m in &rules.starts[p as usize] {
            self.add(e, m);
        }
        let back = &rules.back[p as usize];
        if !back.is_empty() {
            if !self.requests[e as usize].is_empty() {
                self.touch(e);
            }
            let mut groups = std::mem::take(&mut self.groups[e as usize]);
            for group in &mut groups {
                for &(_, m) in at(back, group.letter) {
                    group.sent.push(m);
                    self.sent += 1;
                    self.steps += group.elements.len();
                    for &x in &group.elements {
                        self.add(x, m);
                    }
                }
            }
            self.groups[e as usize] = groups;
        }
        self.steps += rules.with_body[p as usize].len();
        for &i in &rules.with_body[p as usize] {
            let rule = &rules.list[i as usize];
            if !rule.body.iter().all(|&b| b == p || self.has(e, b)) {
                continue;
            }
            match &rule.head {
                Head::Prop(h) => {
                    self.because(i, rule.body.iter().map(|&b| fact(e, b)));
                    self.add(e, *h);
                }
                Head::Clash => self.clashes.push((i, e)),
                Head::Edge(role, filler, count) => {
                    let known =
                        |r: &Request| (r.role, r.filler, r.count) == (*role, *filler, *count);
                    if !self.requests[e as usize].iter().any(known) {
                        self.requests[e as usize].push(Request {
                            role: *role,
                            filler: *filler,
                            count: *count,
                            rule: i,
                            children: Vec::new(),
                        });
                        self.touch(e);
                    }
                }
                Head::Loop(role) => {
                    if !self.loops.contains(&(*role, e)) {
                        self.loops.push((*role, e));
                        self.asked(e, e, Reason::Rule(i));
                        let a = rules.automata.of(*role);
                        let inverse = rules.automata.inverse[a as usize];
                        self.link(a, e, e);
                        self.link(inverse, e, e);
                        self.because(i, rule.body.iter().map(|&b| fact(e, b)));
                        for &(c, p) in &rules.loops {
                            if rules.role_below(a, c) || rules.role_below(inverse, c) {
                                self.add(e, p);
                            }
                        }
                    }
                }
                Head::Choice(_) => self.choices.push((i, e)),
            }
        }
    }

    /// Make the open choices of the elements that the roots use at the moment. Returns
    /// whether there was one.
    fn choose(&mut self) -> bool {
        let rules = self.rules;
        let live = self.live();
        self.steps += live.len() + self.choices.len();
        let mut later = Vec::new();
        let mut chosen = false;
        for (i, e) in std::mem::take(&mut self.choices) {
            let Head::Choice(options) = &rules.list[i as usize].head else {
                unreachable!("only choices are queued");
            };
            if options.iter().any(|&(shown, wanted)| {
                (shown != NONE && self.has(e, shown)) || self.has(e, wanted)
            }) {
                continue;
            }
            if !live[e as usize] {
                later.push((i, e));
                continue;
            }
            let place = if e < self.early {
                e
            } else {
                self.fillers[e as usize] | LETTER
            };
            let wanted = self.way.order(rules, options);
            if self.way.bounds && !rules.bounds.is_empty() {
                // `breaks_bound` reads the children.
                let asked = self.requests[e as usize].iter();
                self.steps += asked.map(|r| 1 + r.children.len()).sum::<usize>();
            }
            let choice = |picked| Choice {
                rule: i,
                place,
                picked,
            };
            let allowed = |p: &&u32| !self.avoid.contains(&choice(**p));
            let picked = *wanted
                .iter()
                .filter(allowed)
                .find(|&&p| {
                    let breaks = self.way.bounds && self.breaks_bound(e, p);
                    !breaks && !rules.would_clash(p, |b| self.has(e, b))
                })
                .or_else(|| wanted.iter().find(allowed))
                .unwrap_or(&wanted[0]);
            self.cause.clear();
            self.cause_at = None;
            self.picked.insert(fact(e, picked), choice(picked));
            self.add(e, picked);
            chosen = true;
        }
        self.choices = later;
        chosen
    }

    /// Whether `p` asserts at `e` an at-most bound that `e`'s successors exceed, or asks for
    /// more successors than a bound at `e` allows.
    fn breaks_bound(&self, e: u32, p: u32) -> bool {
        let rules = self.rules;
        let over = |&(n, letter, filler): &(u32, u32, u32)| {
            let mut found: Vec<u32> = Vec::new();
            for r in &self.requests[e as usize] {
                if !rules.role_below(rules.automata.of(r.role), letter) {
                    continue;
                }
                if r.count > n && rules.below(r.filler, filler) {
                    return true;
                }
                found.extend(r.children.iter().filter(|&&y| self.has(y, filler)));
            }
            found.sort_unstable();
            found.dedup();
            found.len() > n as usize
        };
        if rules
            .bounds
            .get(&p)
            .is_some_and(|bounds| bounds.iter().any(over))
        {
            return true;
        }
        rules.with_body[p as usize].iter().any(|&i| {
            let rule = &rules.list[i as usize];
            let Head::Edge(role, asked, count) = &rule.head else {
                return false;
            };
            rule.body[..] == [p]
                && *count > 1
                && self.props[e as usize].iter().any(|q| {
                    rules.bounds.get(q).is_some_and(|bounds| {
                        bounds.iter().any(|&(n, letter, filler)| {
                            *count > n
                                && rules.role_below(rules.automata.of(*role), letter)
                                && rules.below(*asked, filler)
                        })
                    })
                })
        })
    }

    /// The elements reachable from live roots through current children.
    fn live(&self) -> Vec<bool> {
        let mut live = vec![false; self.props.len()];
        let mut stack: Vec<u32> = (0..self.roots).collect();
        while let Some(e) = stack.pop() {
            if self.dead.contains(&e) || std::mem::replace(&mut live[e as usize], true) {
                continue;
            }
            stack.extend(self.requests[e as usize].iter().flat_map(|r| &r.children));
        }
        live
    }

    /// The choices behind the given facts.
    fn blame(&self, mut stack: Vec<u64>) -> HashSet<Choice> {
        let mut seen = HashSet::new();
        let mut out = HashSet::new();
        while let Some(k) = stack.pop() {
            if !seen.insert(k) {
                continue;
            }
            if let Some(c) = self.picked.get(&k) {
                out.insert(*c);
            } else if let Some(&i) = self.why.get(&k) {
                let n = usize::try_from(self.causes[i]).expect("a length");
                let causes = &self.causes[i + 1..=i + n];
                stack.extend(causes);
                // A fact that came from a child also needs the child to be asked for.
                let x = element_of(k);
                for y in causes.iter().map(|&c| element_of(c)).filter(|&y| y != x) {
                    for r in &self.requests[x as usize] {
                        if r.children.contains(&y) {
                            let body = &self.rules.list[r.rule as usize].body;
                            stack.extend(body.iter().map(|&b| fact(x, b)));
                        }
                    }
                }
            }
        }
        out
    }

    /// Whether the creator end of a new `letter` edge from `x` may have only one successor
    /// over the inverse, so that the child must not be shared.
    fn needs_private(&self, x: u32, letter: u32) -> bool {
        let inverse = self.rules.automata.inverse[letter as usize];
        self.private[x as usize] < MAX_PRIVATE
            && self
                .rules
                .functional
                .iter()
                .any(|&f| self.rules.role_below(inverse, f))
    }

    /// What `x` tells a child over `letter`.
    fn told(&self, x: u32, letter: u32) -> Vec<u32> {
        let inverse = self.rules.automata.inverse[letter as usize];
        self.rules.sent(&self.props[x as usize], inverse)
    }

    /// Which requests of `x` a functional role merges: group numbers, and the requests that
    /// the creator of `x` already serves.
    fn merges(&mut self, x: u32, requests: &[Request]) -> (Vec<usize>, Vec<bool>) {
        let rules = self.rules;
        let letter = |i: usize| rules.automata.of(requests[i].role);
        let inverse = |a: u32| rules.automata.inverse[a as usize];
        let mut group: Vec<usize> = (0..requests.len()).collect();
        let mut served = vec![false; requests.len()];
        for &f in &rules.functional {
            let merged: Vec<usize> = (0..requests.len())
                .filter(|&i| rules.role_below(letter(i), f))
                .collect();
            if merged.is_empty() {
                continue;
            }
            let creators = &self.creators[x as usize];
            let already: Vec<u32> = creators
                .iter()
                .filter(|c| rules.role_below(inverse(c.0), f))
                .map(|c| c.1)
                .collect();
            if already.is_empty() || self.loops.iter().any(|l| l.1 == x) {
                let first = group[merged[0]];
                for &i in &merged {
                    let old = group[i];
                    for g in &mut group {
                        if *g == old {
                            *g = first;
                        }
                    }
                }
                continue;
            }
            for &i in &merged {
                if creators
                    .iter()
                    .all(|c| rules.role_below(inverse(c.0), letter(i)))
                {
                    served[i] = true;
                }
            }
            for &i in merged.iter().filter(|&&i| served[i]) {
                self.cause.clear();
                self.cause_at = None;
                if self.trace.is_some() {
                    let body = &rules.list[requests[i].rule as usize].body;
                    self.because(requests[i].rule, body.iter().map(|&b| fact(x, b)));
                }
                for &p in &already {
                    self.add(p, requests[i].filler);
                }
            }
        }
        (group, served)
    }

    /// The filler for several fillers at one element.
    fn joint(&mut self, mut fillers: Vec<u32>) -> u32 {
        let rules = self.rules;
        fillers.sort_unstable();
        fillers.dedup();
        fillers.retain(|&f| f != rules.top);
        let all = fillers.clone();
        fillers.retain(|&f| {
            !all.iter()
                .any(|&g| g != f && rules.below(g, f) && !(rules.below(f, g) && f < g))
        });
        match fillers[..] {
            [] => rules.top,
            [f] => f,
            _ => {
                let fillers: Rc<[u32]> = fillers.into();
                let fresh = small(self.joints.len());
                let id = *self.joint_index.entry(Rc::clone(&fillers)).or_insert(fresh);
                if id == fresh {
                    self.joints.push(fillers);
                }
                JOINT | id
            }
        }
    }

    /// Give every request of `x` the children its current label calls for.
    fn serve(&mut self, x: u32) -> Result<(), GaveUp> {
        let rules = self.rules;
        let mut requests = std::mem::take(&mut self.requests[x as usize]);
        self.look(requests.len() * (1 + rules.functional.len()))?;
        let (group, served) = self.merges(x, &requests);
        let letters: Vec<u32> = requests.iter().map(|r| rules.automata.of(r.role)).collect();
        let mut joined: HashMap<usize, u32> = HashMap::new();
        let mut all_children = Vec::with_capacity(requests.len());
        for i in 0..requests.len() {
            if served[i] {
                all_children.push(Vec::new());
                continue;
            }
            let members: Vec<usize> = (0..requests.len())
                .filter(|&j| group[j] == group[i] && !served[j])
                .collect();
            if members.len() > 1 {
                let child = if let Some(&y) = joined.get(&group[i]) {
                    y
                } else {
                    let y = self.joint_child(x, &requests, &letters, &members, 0);
                    joined.insert(group[i], y);
                    for &j in &members {
                        self.asked(x, y, Reason::Rule(requests[j].rule));
                    }
                    y
                };
                if requests[i].children.first() != Some(&child) {
                    self.tell_causes(x, letters[i]);
                    self.link(letters[i], x, child);
                }
                all_children.push(vec![child]);
                continue;
            }
            all_children.push(self.own_children(x, i, &requests, &letters)?);
        }
        self.merge_to_bounds(x, &requests, &letters, &mut all_children)?;
        for (request, children) in requests.iter_mut().zip(all_children) {
            request.children = children;
        }
        // Requests are only added by `consequences`, never while serving.
        debug_assert!(self.requests[x as usize].is_empty());
        self.requests[x as usize] = requests;
        Ok(())
    }

    /// Facts told to a child are caused by the facts of `x` that send them.
    fn tell_causes(&mut self, x: u32, letter: u32) {
        self.because(NONE, std::iter::empty());
        if !self.choosing {
            return;
        }
        let rules = self.rules;
        let inverse = rules.automata.inverse[letter as usize];
        for &p in &self.props[x as usize] {
            if !at(&rules.back[p as usize], inverse).is_empty() {
                self.cause.push(fact(x, p));
            }
        }
    }

    fn joint_child(
        &mut self,
        x: u32,
        requests: &[Request],
        letters: &[u32],
        members: &[usize],
        copy: u32,
    ) -> u32 {
        let filler = self.joint(members.iter().map(|&j| requests[j].filler).collect());
        let mut key = Vec::new();
        for &j in members {
            key.extend(self.told(x, letters[j]));
            key.push(LETTER | letters[j]);
            if self.needs_private(x, letters[j]) {
                key.push(PARENT | x);
            }
        }
        key.sort_unstable();
        key.dedup();
        self.tell_causes(x, letters[members[0]]);
        self.element(filler, copy, &key)
    }

    /// Where `x` has more successors than an at-most bound allows, let its requests share as
    /// many as the bound allows.
    fn merge_to_bounds(
        &mut self,
        x: u32,
        requests: &[Request],
        letters: &[u32],
        children: &mut [Vec<u32>],
    ) -> Result<(), GaveUp> {
        let rules = self.rules;
        // Which successors to share is a choice: before those, a clash here would be none.
        if !self.choosing || !self.way.bounds || rules.bounds.is_empty() {
            return Ok(());
        }
        let bounds: Vec<(u32, u32, u32)> = self.props[x as usize]
            .iter()
            .filter_map(|p| rules.bounds.get(p))
            .flatten()
            .copied()
            .collect();
        for (n, letter, filler) in bounds {
            self.look(requests.len() + children.iter().map(Vec::len).sum::<usize>())?;
            let members: Vec<usize> = (0..requests.len())
                .filter(|&i| {
                    rules.role_below(letters[i], letter)
                        && children[i].iter().any(|&y| self.has(y, filler))
                })
                .collect();
            let mut found: Vec<u32> = members
                .iter()
                .flat_map(|&i| children[i].iter().copied())
                .filter(|&y| self.has(y, filler))
                .collect();
            found.sort_unstable();
            found.dedup();
            let most = members.iter().map(|&i| children[i].len()).max();
            if found.len() <= n as usize || most.is_none_or(|m| m > n as usize) {
                continue;
            }
            let asked: usize = members.iter().map(|&i| children[i].len()).sum();
            let work = asked.saturating_mul(members.len());
            if work > MAX_SHARING || self.sharing + work > MAX_SHARING_PER_ROUND {
                continue;
            }
            self.sharing += work;
            self.look(work)?;
            // Requests take the slots in turn, those for the most successors first.
            let n = n as usize;
            let mut order: Vec<usize> = (0..members.len()).collect();
            order.sort_by_key(|&m| std::cmp::Reverse(children[members[m]].len()));
            let mut slots: Vec<Vec<usize>> = vec![Vec::new(); n];
            // Apart from requests with a comparable filler: `own_children` counts a more
            // specific one towards `≥n`, and one successor must not serve both.
            for m in order {
                let near: Vec<bool> = members
                    .iter()
                    .map(|&o| {
                        let (a, b) = (requests[members[m]].filler, requests[o].filler);
                        rules.below(a, b) || rules.below(b, a)
                    })
                    .collect();
                let mut best: Vec<(usize, usize, usize)> = (0..n)
                    .map(|k| {
                        let slot = &slots[k];
                        (slot.iter().filter(|&&o| near[o]).count(), slot.len(), k)
                    })
                    .collect();
                best.sort_unstable();
                for &(_, _, k) in &best[..children[members[m]].len()] {
                    slots[k].push(m);
                }
            }
            let before: Vec<HashSet<u32>> = members
                .iter()
                .map(|&i| requests[i].children.iter().copied().collect())
                .collect();
            let mut shared = vec![Vec::new(); members.len()];
            for (k, slot) in slots.iter().enumerate().filter(|z| !z.1.is_empty()) {
                let these: Vec<usize> = slot.iter().map(|&m| members[m]).collect();
                let y = self.joint_child(x, requests, letters, &these, small(k));
                for &m in slot {
                    let i = members[m];
                    self.asked(x, y, Reason::Rule(requests[i].rule));
                    if !before[m].contains(&y) {
                        self.tell_causes(x, letters[i]);
                        self.link(letters[i], x, y);
                    }
                    shared[m].push(y);
                }
            }
            for (&i, new) in members.iter().zip(shared) {
                children[i] = new;
            }
        }
        Ok(())
    }

    fn own_children(
        &mut self,
        x: u32,
        i: usize,
        requests: &[Request],
        letters: &[u32],
    ) -> Result<Vec<u32>, GaveUp> {
        let rules = self.rules;
        // Every request is compared with every other, and with every pair for a count.
        let n = requests.len();
        self.look(if requests[i].count == 1 { n } else { n * n })?;
        let (filler, letter) = (requests[i].filler, letters[i]);
        // Another request may ask for more: a filler below this one over a role below.
        let covers = |j: usize| {
            j != i
                && rules.role_below(letters[j], letter)
                && rules.below(requests[j].filler, filler)
        };
        let mut count = requests[i].count;
        if count == 1 {
            let dominated = (0..requests.len()).any(|j| {
                let equal =
                    rules.role_below(letter, letters[j]) && rules.below(filler, requests[j].filler);
                covers(j) && (j < i || requests[j].count > 1 || !equal)
            });
            if dominated {
                return Ok(Vec::new());
            }
        } else {
            // More specific requests already give distinct successors.
            let below = |j: usize, i: usize| {
                requests[j].filler != requests[i].filler
                    && rules.role_below(letters[j], letters[i])
                    && rules.below(requests[j].filler, requests[i].filler)
            };
            let mut given: Vec<(u32, u32)> = (0..requests.len())
                .filter(|&j| below(j, i) && !(0..requests.len()).any(|k| below(k, j)))
                .map(|j| (requests[j].filler, requests[j].count))
                .collect();
            given.sort_unstable();
            given.dedup_by_key(|g| g.0);
            let given = given.iter().fold(0u32, |n, g| n.saturating_add(g.1));
            count = count.saturating_sub(given);
        }
        if count > MAX_COPIES {
            return Err(GaveUp::Cardinality);
        }
        if self.alone {
            let y = self.element(filler, 0, &[]);
            if requests[i].children.first() != Some(&y) {
                self.link(letter, x, y);
            }
            return Ok(vec![y]);
        }
        let mut key = self.told(x, letter);
        // What the filler implies on its own needs no context of its own.
        let alone = self
            .keys
            .get(&[][..])
            .and_then(|&k| self.contexts.get(&(filler, 0, k)));
        if let Some(&alone) = alone {
            key.retain(|&m| !self.has(alone, m));
        }
        if let Some(relevance) = &self.relevance {
            if let Some(&e) = relevance.contexts.get(&(filler, letter)) {
                key.retain(|&m| relevance.facts.has(fact(e, m)));
            }
            key.push(LETTER | letter);
        }
        if self.needs_private(x, letter) {
            key.push(PARENT | x);
            key.push(LETTER | letter);
        }
        key.sort_unstable();
        key.dedup();
        let mut children = Vec::new();
        for copy in 0..count {
            self.tell_causes(x, letter);
            let y = self.element(filler, copy, &key);
            self.asked(x, y, Reason::Rule(requests[i].rule));
            if requests[i].children.get(copy as usize) != Some(&y) {
                self.link(letter, x, y);
            }
            children.push(y);
        }
        Ok(children)
    }

    /// Whether the goal is reached. Tested at growing distances: a test costs as much as what
    /// is there.
    fn reached(&mut self) -> bool {
        self.looks += 1;
        if self.goal == 0 || self.looks < self.next_goal {
            return false;
        }
        self.next_goal = self.looks + self.looks / 4;
        let doomed = self.doomed();
        (0..self.goal).all(|e| doomed.contains(&e))
    }

    /// The elements that clash or need one that does.
    fn doomed(&self) -> HashSet<u32> {
        let mut out = HashSet::new();
        let mut stack: Vec<u32> = self.clashes.iter().map(|c| c.1).collect();
        while let Some(y) = stack.pop() {
            if !out.insert(y) {
                continue;
            }
            for &(_, x) in &self.creators[y as usize] {
                let mut children = self.requests[x as usize].iter().flat_map(|r| &r.children);
                if children.any(|&c| c == y) {
                    stack.push(x);
                }
            }
        }
        out
    }

    /// The number of roots that the choices of this round have led to a clash.
    fn spoilt(&self) -> usize {
        let doomed = self.doomed();
        (0..self.roots)
            .filter(|e| doomed.contains(e) && !self.dead.contains(e))
            .count()
    }

    /// The part that live roots use, as an interpretation, and which element became which.
    fn candidate(
        &self,
        o: &InternalOntology,
        individuals: &[(String, u32)],
    ) -> (Candidate, Vec<u32>) {
        let live = self.live();
        let mut number = vec![NONE; live.len()];
        let mut labels = Vec::new();
        let mut elements = Vec::new();
        for (e, _) in live.iter().enumerate().filter(|z| *z.1) {
            number[e] = small(labels.len());
            elements.push(small(e));
            let mut label: Vec<u32> = self.props[e]
                .iter()
                .copied()
                .filter(|&p| p < self.rules.top)
                .collect();
            label.sort_unstable();
            labels.push(label);
        }
        let mut edges = Vec::new();
        let mut push = |x: u32, role: Signed, y: u32| {
            let (from, to) = (number[x as usize], number[y as usize]);
            if from != NONE && to != NONE {
                edges.push(Edge {
                    from,
                    role: role / 2,
                    inverse: role % 2 == 1,
                    to,
                });
            }
        };
        for (x, requests) in (0u32..).zip(&self.requests) {
            for r in requests {
                for &y in &r.children {
                    push(x, r.role, y);
                }
            }
        }
        for &(role, x) in &self.loops {
            push(x, role, x);
        }
        for &(x, role, y) in &self.fixed {
            push(x, role, y);
            push(y, role ^ 1, x);
        }
        edges.sort_unstable();
        edges.dedup();
        let role = |i| o.vocabulary.role_iri(RoleId::new(small(i))).to_owned();
        let candidate = Candidate {
            classes: o.vocabulary.classes().map(|c| c.1.to_owned()).collect(),
            roles: (0..o.vocabulary.num_roles()).map(role).collect(),
            labels,
            edges,
            individuals: individuals
                .iter()
                .map(|(name, e)| (name.clone(), number[*e as usize]))
                .collect(),
        };
        (candidate, elements)
    }
}

/// The part of the construction that both orders of choice share.
pub(super) struct Constructor<'a> {
    ontology: &'a InternalOntology,
    start: Build<'a>,
    individuals: Vec<(String, u32)>,
    clashing: Vec<u32>,
    explained: Vec<Vec<u32>>,
}

impl<'a> Constructor<'a> {
    /// Build everything that needs no choice, for `classes` (converted class ids) and the
    /// individuals in `names`, which conversion need not know.
    pub(super) fn new(
        ontology: &'a InternalOntology,
        rules: &'a Rules,
        classes: &[u32],
        names: &[String],
        limits: &'a Limits,
        cost: &mut Cost,
    ) -> Result<Self, GaveUp> {
        let relevance = if limits.relevance {
            Some(Rc::new(relevance(rules, classes, limits, cost, false)?))
        } else {
            None
        };
        let mut b = Build::new(rules, limits, relevance);
        let individuals = b.populate(ontology, classes, names);
        b.alone = true;
        b.run(cost)?;
        b.alone = false;
        b.done = small(b.props.len());
        for e in 0..b.roots {
            b.touch(e);
        }
        b.run(cost)?;
        let dead = b.doomed();
        if individuals.iter().any(|(_, e)| dead.contains(e)) {
            return Err(GaveUp::IndividualClash);
        }
        let clashing = (0u32..)
            .zip(classes)
            .filter(|(e, _)| dead.contains(e))
            .map(|(_, &c)| c)
            .collect::<Vec<u32>>();
        let explained = b.explain(ontology, &clashing);
        b.facts.freeze();
        b.dead = Rc::new(dead);
        b.early = small(b.props.len());
        b.choosing = true;
        Ok(Self {
            ontology,
            start: b,
            individuals,
            clashing,
            explained,
        })
    }

    /// Make the choices, in one way, and hand over the structure of every round:
    /// avoiding a choice that failed at one element can cost another element its witness, so
    /// a later round is not always better. `take` returns the elements of the candidate that
    /// failed its check, whose own choices are then avoided too, or `None` to stop.
    ///
    /// Without `every`, a structure is handed over only once no root leads to a clash, or once
    /// further rounds do not help: the one with the fewest such roots. A check of a large
    /// structure takes longer than a round of choices.
    pub(super) fn build(
        &self,
        way: Way,
        every: bool,
        cost: &mut Cost,
        mut take: impl FnMut(Candidate) -> Option<Vec<u32>>,
    ) -> Result<(), GaveUp> {
        let mut avoid: HashSet<Choice> = HashSet::new();
        let mut best: Option<(usize, _)> = None;
        let mut worse = 0;
        let rounds = self.start.limits.max_choice_rounds;
        for round in 0..rounds {
            let mut b = self.start.clone();
            b.way = way;
            b.avoid = Rc::new(avoid);
            if way.bounds && !b.rules.bounds.is_empty() {
                // Their successors were made before any could be shared.
                for e in 0..b.props.len() {
                    if b.props[e].iter().any(|p| b.rules.bounds.contains_key(p)) {
                        b.touch(small(e));
                    }
                }
            }
            b.run(cost)?;
            cost.choice_rounds += 1;
            cost.contexts = cost.contexts.max(b.props.len());
            cost.facts = cost.facts.max(b.facts.len());
            let clashes = b.clashes.iter().filter(|c| !b.dead.contains(&c.1));
            let seeds = clashes
                .flat_map(|&(i, e)| {
                    let rule = &b.rules.list[i as usize];
                    rule.body.iter().map(move |&p| fact(e, p))
                })
                .collect();
            avoid = b.blame(seeds);
            avoid.extend(b.avoid.iter().copied());
            let before = b.avoid.len();
            let spoilt = if every { 0 } else { b.spoilt() };
            let better = every || best.as_ref().is_none_or(|(n, _)| spoilt < *n);
            if better {
                worse = 0;
                let (candidate, elements) = b.candidate(self.ontology, &self.individuals);
                best = Some((spoilt, (candidate, elements, std::mem::take(&mut b.picked))));
            } else {
                worse += 1;
            }
            drop(b);
            let last = round + 1 == rounds || avoid.len() == before || worse == MAX_WORSE;
            if spoilt > 0 && !last {
                continue;
            }
            let (_, (candidate, elements, picked)) = best.take().expect("set above or before");
            let Some(failing) = take(candidate) else {
                break;
            };
            let failing: HashSet<u32> = failing.iter().map(|&e| elements[e as usize]).collect();
            let picked = picked
                .iter()
                .filter(|p| failing.contains(&element_of(*p.0)));
            avoid.extend(picked.map(|p| *p.1));
            if avoid.len() == before || (last && !every) {
                break;
            }
        }
        Ok(())
    }

    /// Give the `root`th element its children, within `limits` from now on.
    #[cfg(test)]
    pub(super) fn serve(&self, root: u32, limits: &Limits) -> Result<(), GaveUp> {
        let mut b = self.start.clone();
        b.limits = limits;
        b.steps = 0;
        b.serve(root)
    }

    /// Classes whose element clashed before any choice (converted class ids). Leads only.
    pub(super) fn clashing(&self) -> &[u32] {
        &self.clashing
    }

    /// For each of [`Self::clashing`], in this order, the axioms (positions in the converted
    /// ontology) that the construction used on the way to the clash; sorted. Empty: not known.
    /// A lead as well: whether they make the class unsatisfiable is for a sound reasoner to
    /// say.
    pub(super) fn explained(&self) -> &[Vec<u32>] {
        &self.explained
    }
}

fn relevance(
    rules: &Rules,
    classes: &[u32],
    limits: &Limits,
    cost: &mut Cost,
    for_clashes: bool,
) -> Result<Relevance, GaveUp> {
    let mut m = Merged {
        rules,
        facts: Table::default(),
        sent: 0,
        props: Vec::new(),
        fillers: Vec::new(),
        contexts: HashMap::new(),
        groups: Vec::new(),
        edges: HashSet::new(),
        steps: Vec::new(),
        queue: Vec::new(),
    };
    // Roots have no incoming edge: `NONE` stands for its letter.
    for &c in classes {
        m.element(c, NONE);
    }
    let of: HashMap<u32, u32> = rules
        .individuals
        .iter()
        .map(|(&i, &p)| (i, m.element(p, NONE)))
        .collect();
    for &(x, role, y, _) in &rules.assertions {
        m.edge(rules.automata.of(role), of[&x], of[&y]);
    }
    m.run(limits, cost)?;
    m.relevant(limits, for_clashes)
}
