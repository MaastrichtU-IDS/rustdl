//! Bounded candidate construction only. Search incompleteness can never
//! establish unsatisfiability, and every candidate goes through verify.
use super::{
    ClassId, Duration, Expr, HashMap, HashSet, Instant, Names, Query, Source, verify::Model,
};
use batsat::{Callbacks, Lit, Solver, SolverInterface, lbool};
use std::sync::atomic::Ordering::Relaxed;
struct Deadline(Instant);
impl Callbacks for Deadline {
    fn stop(&self) -> bool {
        Instant::now() >= self.0
    }
}
// Source names are dense integers. Allocate one contiguous page on first
// use, separating unary and binary interpretations even for the same name.
// UNDEF cells are never submitted to SAT. Allocate variables on demand
// to preserve variable order and avoid materializing unused role edges.
#[derive(Default)]
struct Atoms {
    offsets: Vec<[usize; 2]>,
    // Decode only names with allocated pages. A punned name has
    // separate class and role pages but must be visited just once.
    used: Vec<usize>,
    literals: Vec<Lit>,
}

impl Atoms {
    fn index(&mut self, name: usize, i: usize, j: usize, size: usize) -> usize {
        if name >= self.offsets.len() {
            self.offsets.resize(name + 1, [usize::MAX; 2]);
        }
        if self.offsets[name] == [usize::MAX; 2] {
            self.used.push(name);
        }
        let class = j == size;
        let base = &mut self.offsets[name][usize::from(class)];
        if *base == usize::MAX {
            *base = self.literals.len();
            self.literals
                .resize(*base + if class { size } else { size * size }, Lit::UNDEF);
        }
        *base + if class { i } else { i * size + j }
    }

    fn iter(&self, size: usize) -> impl Iterator<Item = (usize, usize, usize, Lit)> + Clone + '_ {
        self.used.iter().flat_map(move |&name| {
            let offsets = &self.offsets[name];
            offsets
                .iter()
                .enumerate()
                .filter(|&(_, &base)| base != usize::MAX)
                .flat_map(move |(kind, &base)| {
                    let len = if kind == 1 { size } else { size * size };
                    self.literals[base..base + len]
                        .iter()
                        .enumerate()
                        .filter_map(move |(k, &v)| {
                            let (i, j) = if kind == 1 {
                                (k, size)
                            } else {
                                (k / size, k % size)
                            };
                            (v != Lit::UNDEF).then_some((name, i, j, v))
                        })
                })
        })
    }
}

pub(super) struct Search {
    // Append only, in solver variable order. No role atoms or auxiliaries.
    classes: Option<Vec<(usize, usize, Lit)>>,
    encoded: Vec<bool>,
    encoded_count: usize,
    fresh_cost: Duration,
    queries: usize,
    b: Solver<Deadline>,
    yes: Lit,
    vars: Atoms,
    scratch: Vec<Lit>,
    fillers: hashbrown::HashMap<(usize, usize), Lit>,
    // Full definitions only. Assumptions never become part of this key.
    existentials: hashbrown::HashMap<(usize, usize, usize), Lit>,
    n: usize,
    cnf: usize,
    end: Instant,
    cut: bool,
}
// Rebuild when fewer than half of the requested axioms are present,
// or the accumulated solver carries more than twice the useful axioms.
fn useful(overlap: usize, requested: usize, stored: usize) -> bool {
    2 * overlap >= requested.max(stored)
}
fn overpriced(solve: Duration, initial: Duration) -> bool {
    solve > initial.saturating_mul(2).max(Duration::from_micros(500))
}
// Keep the root first, then inactive classes, then the optional
// element-zero exclusions. Only the last group can be dropped on retry.
fn query_literals(
    classes: impl Iterator<Item = (usize, usize, Lit)> + Clone,
    ordered: bool,
    root_lit: Lit,
    root: usize,
    on: &[bool],
    source: &Source,
    proven: Option<&dyn Fn(ClassId) -> bool>,
) -> (Vec<Lit>, usize) {
    let mut assumptions = vec![root_lit];
    for (t, _, v) in classes.clone() {
        if !on[t] {
            assumptions.push(!v);
        }
    }
    if !ordered {
        assumptions[1..].sort_unstable_by_key(|lit| lit.var().idx());
    }
    let base_len = assumptions.len();
    if let Some(known) = proven {
        for (t, i, v) in classes {
            if i == 0 && t != root && on[t] && source.ids.get(&t).is_some_and(|&id| !known(id)) {
                assumptions.push(!v);
            }
        }
        if !ordered {
            assumptions[base_len..].sort_unstable_by_key(|lit| lit.var().idx());
        }
    }
    (assumptions, base_len)
}
impl Search {
    fn new(d: usize, count: usize, until: Instant, compact: bool) -> Self {
        let mut b = Solver::new(batsat::SolverOpts::default(), Deadline(until));
        let yes = Lit::new(b.new_var_default(), true);
        let mut fresh = Search {
            end: until,
            cut: false,
            b,
            yes,
            classes: compact.then(Vec::new),
            vars: Atoms::default(),
            scratch: Vec::with_capacity(3),
            fillers: hashbrown::HashMap::new(),
            existentials: hashbrown::HashMap::new(),
            n: d,
            cnf: 0,
            encoded: vec![false; count],
            encoded_count: 0,
            fresh_cost: Duration::ZERO,
            queries: 0,
        };
        fresh.short([yes]);
        fresh
    }

    fn var(&mut self) -> Lit {
        Lit::new(self.b.new_var_default(), true)
    }
    fn emit(&mut self, x: &mut Vec<Lit>) {
        self.cnf += 1;
        if self.cnf > 2_000_000 || self.cnf.is_multiple_of(1024) && Instant::now() >= self.end {
            self.cut = true;
        }
        if self.cut {
            return;
        }
        self.b.add_clause_reuse(x);
    }
    fn short<const N: usize>(&mut self, clause: [Lit; N]) {
        let mut buf = std::mem::take(&mut self.scratch);
        buf.clear();
        buf.extend(clause);
        self.emit(&mut buf);
        self.scratch = buf;
    }

    // Order the non-root elements by a prefix of their class labels.
    // These are search restrictions, never consequences of the ontology.
    // In particular, element 1 can be pinned by an assertion. Failure
    // under this order is inconclusive and this solver must stay private.
    fn order_elements(&mut self, labels: &[usize]) {
        for i in 1..self.n - 1 {
            let mut equal = self.yes;
            for &name in labels {
                let left = self.atom(name, i, self.n);
                let right = self.atom(name, i + 1, self.n);
                self.short([!equal, left, !right]);
                // Under equal, 01 is forbidden. Only 10 breaks the tie.
                let differs = self.and_pair(left, !right);
                equal = self.and_pair(equal, !differs);
            }
        }
    }

    fn atom(&mut self, r: usize, i: usize, j: usize) -> Lit {
        let index = self.vars.index(r, i, j, self.n);
        let v = self.vars.literals[index];
        if v != Lit::UNDEF {
            return v;
        }
        let v = self.var();
        self.vars.literals[index] = v;
        if j == self.n
            && let Some(classes) = &mut self.classes
        {
            classes.push((r, i, v));
        }
        v
    }
    // Match and()'s constant folding, variable order and three clauses
    // without allocating a temporary vector per possible successor.
    fn and_pair(&mut self, a: Lit, b: Lit) -> Lit {
        if a == !self.yes || b == !self.yes {
            return !self.yes;
        }
        if a == self.yes {
            return b;
        }
        if b == self.yes {
            return a;
        }
        let x = self.var();
        self.short([!x, a]);
        self.short([!x, b]);
        self.short([!a, !b, x]);
        x
    }

    fn and(&mut self, mut a: Vec<Lit>) -> Lit {
        if a.contains(&!self.yes) {
            return !self.yes;
        }
        a.retain(|v| *v != self.yes);
        if a.is_empty() {
            return self.yes;
        }
        if a.len() == 1 {
            return a[0];
        }
        let x = self.var();
        for l in &mut a {
            self.short([!x, *l]);
            *l = !*l;
        }
        a.push(x);
        self.emit(&mut a);
        x
    }
    fn or(&mut self, a: Vec<Lit>) -> Lit {
        !self.and(a.into_iter().map(|x| !x).collect())
    }
    fn edge(&mut self, n: &Names, r: usize, i: usize, j: usize) -> Lit {
        if n.v[r] == "owl:topObjectProperty" {
            self.yes
        } else {
            self.atom(r, i, j)
        }
    }
    // One literal per possible successor, including the subject itself.
    fn witnesses(&mut self, names: &Names, role: usize, filler: &Expr, i: usize) -> Vec<Lit> {
        (0..self.n)
            .map(|j| {
                let edge = self.edge(names, role, i, j);
                let value = if filler.a.is_empty() {
                    self.exp(names, filler, j)
                } else {
                    // The expression tree is immutable during ax(). The cache
                    // is cleared between axioms, before addresses can recur.
                    let key = (std::ptr::from_ref(filler).addr(), j);
                    if let Some(&lit) = self.fillers.get(&key) {
                        lit
                    } else {
                        let lit = self.exp(names, filler, j);
                        self.fillers.insert(key, lit);
                        lit
                    }
                };
                self.and_pair(edge, value)
            })
            .collect()
    }
    fn exists(&mut self, names: &Names, role: usize, filler: &Expr, i: usize) -> Lit {
        let key = (role, filler.t, i);
        if filler.a.is_empty()
            && let Some(&v) = self.existentials.get(&key)
        {
            return v;
        }
        let choices = self.witnesses(names, role, filler, i);
        let value = self.or(choices);
        if filler.a.is_empty() {
            self.existentials.insert(key, value);
        }
        value
    }
    // (A and B) -> (C or D) is a single clause. Only flatten these
    // polarities, retaining full definitions for every nested expression.
    fn inclusion(&mut self, names: &Names, lhs: &Expr, rhs: &Expr, i: usize) {
        let mut clause = Vec::new();
        if names.v[lhs.t] == "ObjectIntersectionOf" {
            clause.extend(lhs.a.iter().map(|x| !self.exp(names, x, i)));
        } else {
            clause.push(!self.exp(names, lhs, i));
        }
        match names.v[rhs.t].as_str() {
            "ObjectUnionOf" => clause.extend(rhs.a.iter().map(|x| self.exp(names, x, i))),
            "ObjectSomeValuesFrom" => {
                clause.push(self.exists(names, rhs.a[0].t, &rhs.a[1], i));
            }
            _ => clause.push(self.exp(names, rhs, i)),
        }
        self.emit(&mut clause);
    }
    fn exp(&mut self, names: &Names, expr: &Expr, i: usize) -> Lit {
        if self.cut {
            return !self.yes;
        }
        let args = &expr.a;
        let op = names.v[expr.t].as_str();
        match op {
            "owl:Nothing" => !self.yes,
            "owl:Thing" => self.yes,
            "ObjectComplementOf" => !self.exp(names, &args[0], i),
            "ObjectIntersectionOf" | "ObjectUnionOf" => {
                let terms = args.iter().map(|x| self.exp(names, x, i)).collect();
                if op == "ObjectUnionOf" {
                    self.or(terms)
                } else {
                    self.and(terms)
                }
            }
            "ObjectSomeValuesFrom" | "ObjectMaxCardinality" | "ObjectMinCardinality" => {
                let off = usize::from(op != "ObjectSomeValuesFrom");
                assert_eq!(args.len(), off + 2);
                let threshold = if off == 0 {
                    1
                } else {
                    names.v[args[0].t]
                        .parse::<usize>()
                        .expect("source cardinality")
                        + usize::from(op == "ObjectMaxCardinality")
                };
                if self.classes.is_some() && threshold == 1 {
                    let any = self.exists(names, args[off].t, &args[off + 1], i);
                    return if op == "ObjectMaxCardinality" {
                        !any
                    } else {
                        any
                    };
                }
                // dp[count] means at least count distinct domain elements seen so far
                // satisfy both the edge and its filler. Include j == i and
                // allow the very same j in other existential restrictions.
                let mut dp = vec![!self.yes; threshold + 1];
                dp[0] = self.yes;
                for j in 0..self.n {
                    let edge = self.edge(names, args[off].t, i, j);
                    let filler = self.exp(names, &args[off + 1], j);
                    let witness = self.and_pair(edge, filler);
                    for count in (1..=threshold).rev() {
                        let t = self.and_pair(witness, dp[count - 1]);
                        dp[count] = !self.and_pair(!dp[count], !t);
                    }
                }
                if op == "ObjectMaxCardinality" {
                    !dp[threshold]
                } else {
                    dp[threshold]
                }
            }
            _ => {
                assert!(op.starts_with('<') && args.is_empty(), "{op}");
                self.atom(expr.t, i, self.n)
            }
        }
    }
    fn ax(&mut self, names: &Names, axiom: &Expr) {
        self.fillers.clear();
        let args = &axiom.a;
        let op = names.v[axiom.t].as_str();
        let size = self.n;
        if op == "ClassAssertion" {
            let l = self.exp(names, &args[0], 1.min(size - 1));
            self.short([l]);
            return;
        }
        for i in 0..size {
            if self.cut {
                return;
            }
            match op {
                "SubClassOf" if self.classes.is_some() => {
                    self.inclusion(names, &args[0], &args[1], i);
                }
                "SubClassOf" | "EquivalentClasses" | "DisjointClasses" => {
                    let terms: Vec<_> = args
                        .iter()
                        .map(|premise| self.exp(names, premise, i))
                        .collect();
                    for j in 1..terms.len() {
                        if op == "DisjointClasses" {
                            for k in 0..j {
                                self.short([!terms[k], !terms[j]]);
                            }
                        } else {
                            self.short([!terms[0], terms[j]]);
                            if op == "EquivalentClasses" {
                                self.short([terms[0], !terms[j]]);
                            }
                        }
                    }
                }
                "IrreflexiveObjectProperty" => {
                    let role = self.edge(names, args[0].t, i, i);
                    self.short([!role]);
                }
                _ => {
                    for j in 0..size {
                        let role = args[0].t;
                        let chain = names.v[role] == "ObjectPropertyChain";
                        if op == "TransitiveObjectProperty" || chain {
                            let (left, right, target) = if chain {
                                assert_eq!(args[0].a.len(), 2);
                                (args[0].a[0].t, args[0].a[1].t, args[1].t)
                            } else {
                                (role, role, role)
                            };
                            let implied = self.edge(names, target, i, j);
                            for k in 0..size {
                                let premise = self.edge(names, left, i, k);
                                let consequence = self.edge(names, right, k, j);
                                self.short([!premise, !consequence, implied]);
                            }
                            continue;
                        }
                        let premise = self.edge(names, role, i, j);
                        let consequence = match op {
                            "SubObjectPropertyOf" | "EquivalentObjectProperties" => {
                                self.edge(names, args[1].t, i, j)
                            }
                            "InverseObjectProperties" => self.edge(names, args[1].t, j, i),
                            "SymmetricObjectProperty" => self.edge(names, role, j, i),
                            "ObjectPropertyDomain" | "ObjectPropertyRange" => self.exp(
                                names,
                                &args[1],
                                if op == "ObjectPropertyDomain" { i } else { j },
                            ),
                            _ => panic!("{op}"),
                        };
                        self.short([!premise, consequence]);
                        if op == "InverseObjectProperties" || op == "EquivalentObjectProperties" {
                            self.short([premise, !consequence]);
                        }
                    }
                }
            }
        }
    }
}
// Cheap reachability in a one-element abstraction. Omitting an axiom here
// cannot license an answer. The checker uses the entire original document.
fn possible(e: &Expr, n: &Names, on: &[bool]) -> bool {
    let a = &e.a;
    match n.v[e.t].as_str() {
        "owl:Nothing" => false,
        "owl:Thing" | "ObjectComplementOf" | "ObjectMaxCardinality" => true,
        "ObjectIntersectionOf" => a.iter().all(|v| possible(v, n, on)),
        "ObjectUnionOf" => a.iter().any(|v| possible(v, n, on)),
        "ObjectSomeValuesFrom" => on[a[0].t] && possible(&a[1], n, on),
        "ObjectMinCardinality" => n.v[a[0].t] == "0" || on[a[1].t] && possible(&a[2], n, on),
        _ => on[e.t],
    }
}
fn mark(e: &Expr, n: &Names, on: &mut [bool], notify: &mut impl FnMut(usize)) {
    match n.v[e.t].as_str() {
        "ObjectComplementOf" | "ObjectMaxCardinality" | "owl:Nothing" => (),
        "ObjectMinCardinality" => {
            for v in &e.a[1..] {
                mark(v, n, on, notify);
            }
        }
        _ if e.a.is_empty() => {
            if !on[e.t] {
                on[e.t] = true;
                notify(e.t);
            }
        }
        _ => {
            for v in &e.a {
                mark(v, n, on, notify);
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Selection {
    on: Vec<bool>,
    active: Vec<u64>,
}
impl Selection {
    fn contains(&self, index: usize) -> bool {
        self.active[index / 64] & (1u64 << (index % 64)) != 0
    }

    // Preserve source order (hence variable order) without testing every
    // axiom in the source for each root.
    fn indices(&self) -> impl Iterator<Item = usize> + '_ {
        self.active.iter().enumerate().flat_map(|(word, &bits)| {
            let mut left = bits;
            std::iter::from_fn(move || {
                if left == 0 {
                    return None;
                }
                let bit = left.trailing_zeros() as usize;
                left &= left - 1;
                Some(word * 64 + bit)
            })
        })
    }

    fn consider(&mut self, n: &Names, i: usize, e: &Expr, notify: &mut impl FnMut(usize)) {
        if self.contains(i) {
            return;
        }
        let a = &e.a;
        let op = n.v[e.t].as_str();
        let enabled = match op {
            "SubClassOf" => possible(&a[0], n, &self.on),
            "EquivalentClasses" => a.iter().any(|v| possible(v, n, &self.on)),
            "ObjectPropertyDomain" | "ObjectPropertyRange" => self.on[a[0].t],
            "DisjointClasses" => a.iter().filter(|v| possible(v, n, &self.on)).count() >= 2,
            _ => true,
        };
        if enabled {
            self.active[i / 64] |= 1u64 << (i % 64);
            match op {
                "ClassAssertion" => mark(&a[0], n, &mut self.on, notify),
                "SubClassOf" | "ObjectPropertyDomain" | "ObjectPropertyRange" => {
                    mark(&a[1], n, &mut self.on, notify);
                }
                "DisjointClasses" => (),
                _ => {
                    for v in a {
                        mark(v, n, &mut self.on, notify);
                    }
                }
            }
        }
    }
    fn scan(n: &Names, axs: &[Expr], root: Option<usize>, end: Option<Instant>) -> Option<Self> {
        let mut state = Self {
            on: vec![false; n.v.len()],
            active: vec![0; axs.len().div_ceil(64)],
        };
        if let Some(t) = root {
            state.on[t] = true;
        }
        loop {
            let mut changed = false;
            for (i, e) in axs.iter().enumerate() {
                if i % 512 == 0 && end.is_some_and(|d| Instant::now() >= d) {
                    return None;
                }
                state.consider(n, i, e, &mut |_| changed = true);
            }
            if !changed {
                return Some(state);
            }
        }
    }
}

// All guards are monotone in on. Start with the least fixed point without
// a query, then revisit every inactive guard mentioning a newly marked term.
// Keep the original axiom order when passing the resulting bitmap to SAT.
pub(super) struct Index {
    base: Selection,
    watchers: Vec<Vec<usize>>,
}
impl Index {
    pub(super) fn build(n: &Names, axs: &[Expr], end: Option<Instant>) -> Option<Self> {
        fn watch(e: &Expr, i: usize, watchers: &mut [Vec<usize>]) {
            let bucket = &mut watchers[e.t];
            if bucket.last() != Some(&i) {
                bucket.push(i);
            }
            for arg in &e.a {
                watch(arg, i, watchers);
            }
        }
        let base = Selection::scan(n, axs, None, end)?;
        let mut watchers = vec![vec![]; n.v.len()];
        for (i, e) in axs.iter().enumerate() {
            if i % 512 == 0 && end.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
            if base.contains(i) {
                continue;
            }
            let guard = match n.v[e.t].as_str() {
                "SubClassOf" | "ObjectPropertyDomain" | "ObjectPropertyRange" => &e.a[..1],
                _ => &e.a[..],
            };
            for arg in guard {
                watch(arg, i, &mut watchers);
            }
        }
        Some(Self { base, watchers })
    }
    pub(super) fn demands(&self, source: &Source, root: usize) -> (usize, usize) {
        // Only a scheduling hint. Restrictions in the unconditional
        // base need no watcher and may be absent from this estimate.
        role_demands(source, &self.watchers[root], root)
    }

    fn query(&self, n: &Names, axs: &[Expr], root: usize, end: Instant) -> Option<Selection> {
        if Instant::now() >= end {
            return None;
        }
        let mut state = self.base.clone();
        let mut pending = Vec::new();
        if !state.on[root] {
            state.on[root] = true;
            pending.push(root);
        }
        while let Some(t) = pending.pop() {
            for (j, &i) in self.watchers[t].iter().enumerate() {
                if j % 512 == 0 && Instant::now() >= end {
                    return None;
                }
                state.consider(n, i, &axs[i], &mut |v| pending.push(v));
            }
        }
        Some(state)
    }
}
// Count direct existential restrictions and the distinct roles they use.
// This only guides domain size and ordering, never a logical conclusion.
fn role_demands(source: &Source, relevant: &[usize], root: usize) -> (usize, usize) {
    let mut roles = HashSet::new();
    let mut count = 0;
    for &i in relevant {
        let ax = &source.axioms[i];
        if source.names.v[ax.t] == "SubClassOf"
            && ax.a[0].t == root
            && source.names.v[ax.a[1].t] == "ObjectSomeValuesFrom"
        {
            count += 1;
            roles.insert(ax.a[1].a[0].t);
        }
    }
    (count, roles.len())
}

// Pick a deterministic vocabulary for the ordering, starting with the
// root and following positive inclusions. This is only a priority list.
fn order_labels(source: &Source, relevant: &[usize], root: usize, end: Instant) -> Vec<usize> {
    fn collect(n: &Names, expr: &Expr, labels: &mut Vec<usize>) {
        if labels.len() >= 64 {
            return;
        }
        match n.v[expr.t].as_str() {
            "ObjectIntersectionOf" => {
                for arg in &expr.a {
                    collect(n, arg, labels);
                }
            }
            "ObjectSomeValuesFrom" => collect(n, &expr.a[1], labels),
            iri if iri.starts_with('<') && !labels.contains(&expr.t) => labels.push(expr.t),
            _ => {}
        }
    }
    let mut labels = vec![root];
    let n = &source.names;
    loop {
        let before = labels.len();
        for &index in relevant {
            if labels.len() >= 64 || Instant::now() >= end {
                return labels;
            }
            let ax = &source.axioms[index];
            match n.v[ax.t].as_str() {
                "SubClassOf" if labels.contains(&ax.a[0].t) => collect(n, &ax.a[1], &mut labels),
                "EquivalentClasses" if ax.a.iter().any(|a| labels.contains(&a.t)) => {
                    for arg in &ax.a {
                        collect(n, arg, &mut labels);
                    }
                }
                _ => {}
            }
        }
        if before == labels.len() {
            return labels;
        }
    }
}

pub(super) fn find(source: &Source, root: usize, end: Instant) -> Option<HashSet<ClassId>> {
    find_with_limit(source, root, end, None, Query::Label)
}

pub(super) fn find_with_limit(
    source: &Source,
    root: usize,
    end: Instant,
    proven: Option<&dyn Fn(ClassId) -> bool>,
    query: Query,
) -> Option<HashSet<ClassId>> {
    let n = &source.names;
    let axs = &source.axioms;

    let start = Instant::now();
    let selected = match &source.selection {
        Some(index) => index.query(n, axs, root, end),
        None => Selection::scan(n, axs, Some(root), Some(end)),
    };
    let Some(selected) = selected else {
        source.select.record(start);
        return None;
    };
    let relevant: Vec<_> = selected.indices().collect();
    let on = selected.on;
    source.select.record(start);
    // Keep distinct domain sizes in distinct solver slots.
    let mut ordered_frontier = false;
    let schedule: &[(usize, u64)] = if query == Query::Local {
        &[(4, 50), (6, 100)]
    } else if query == Query::CompactBatch {
        // After a complete label pass, even a failed pooled query can
        // leave a small group that a fresh compact encoding settles.
        &[(4, 25), (6, 50), (8, 240)]
    } else if query == Query::Large {
        // The last slot is only used for dense rows.
        &[(8, 145), (12, 255), (12, 400)]
    } else if let Query::Focus(size) = query {
        &[(size, 800)]
    } else if let Query::Frontier { short } = query {
        // Several fillers on one role can require a different domain
        // than a mix of roles with interchangeable successors.
        let (demands, distinct) = role_demands(source, &relevant, root);
        // Independent roles have less successor symmetry to break.
        // Try a plain encoding before allocating the larger domain.
        ordered_frontier = demands == 1 || (distinct > 1 && distinct < demands);
        if distinct > 1 && distinct == demands {
            &[(12, 550), (14, 750), (11, 600)]
        } else if demands == 1 {
            // A single explicit successor can hide a deep definition.
            // Start with more room before retrying without ordering.
            // In a short walk avoid losing a nearly finished ordered
            // model to a restart. A failed encoding can still retry.
            if short {
                &[(16, 1800), (15, 100)]
            } else {
                &[(16, 1200), (15, 700)]
            }
        } else if ordered_frontier {
            &[(13, 1100), (11, 800)]
        } else if demands > 1 {
            &[(13, 650), (11, 800), (14, 500)]
        } else if relevant.iter().any(|&i| {
            let ax = &axs[i];
            n.v[ax.t] == "EquivalentClasses" && ax.a.iter().any(|x| x.t == root)
        }) {
            &[(14, 1100), (10, 800)]
        } else {
            // With inherited constraints and no direct definition,
            // prefer a medium domain before the wider fallback.
            &[(10, 1300), (14, 600)]
        }
    } else if query == Query::Regroup {
        &[(11, 330)]
    } else if query == Query::ParentWitness {
        &[(6, 30)]
    } else if query == Query::Class {
        &[(4, 4)]
    } else if query == Query::Rescue {
        // Vary the domain before repeating size 12. All attempts
        // share the walk deadline and use a fresh solver.
        &[(9, 300), (10, 215), (14, 400), (13, 235), (12, 240)]
    } else if query != Query::Label {
        &[(3, 18)]
    } else if proven.is_some() {
        &[(2, 12), (3, 13)]
    } else {
        &[(2, 100), (10, 450), (16, 1450)]
    };
    #[cfg(test)]
    let schedule: &[(usize, u64)] = if query == Query::Replay {
        // Fresh slots only. Allow more time to reconstruct certificates
        // originally found via other rows, forcing a single exclusion.
        &[(4, 1500), (6, 2500), (10, 3000)]
    } else {
        schedule
    };
    #[cfg(test)]
    let schedule: &[(usize, u64)] = match query {
        Query::Module(size) => &[(size, 150_000)],
        _ => schedule,
    };
    let mut dense = false;
    let mut order_first = false;
    let mut plain_definition = false;
    let mut implicit_targets = false;
    for (attempt, &(d, ms)) in schedule.iter().enumerate() {
        let portfolio = query == Query::Large && dense;
        if query == Query::Large && attempt == 2 && !portfolio {
            break;
        }
        // For a defined root with no live exclusions the search is
        // just satisfiability. Try a smaller fresh domain before 12.
        // With only implicit successor demands, try two independent
        // domain sizes for live exclusions instead of ordering size 12.
        let d = if portfolio && implicit_targets {
            if attempt == 1 { 14 } else { 10 }
        } else if portfolio && attempt == 1 && plain_definition {
            11
        } else {
            d
        };
        let private = portfolio
            || matches!(
                query,
                Query::CompactBatch
                    | Query::Focus(_)
                    | Query::Rescue
                    | Query::Regroup
                    | Query::Frontier { .. }
            );
        let ordered = (ordered_frontier && attempt == 0)
            || (portfolio && !implicit_targets && (order_first == (attempt == 1)));
        // Keep the shorter portfolio unchanged when the caller supplied
        // only the standard row budget. An extended row can spend its
        // extra allowance on the first independent search.
        let ms = if portfolio && attempt == 1 {
            let allowance = end.saturating_duration_since(start);
            if ordered && allowance > Duration::from_millis(600) {
                950
            } else if allowance > Duration::from_millis(400) {
                550
            } else {
                350
            }
        } else {
            ms
        };
        // Release idle smaller solvers before the first private allocation.
        if portfolio && attempt == 1 {
            for size in [4, 6] {
                source.solvers[size]
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .take();
            }
        }
        let slot = &source.solvers[d];
        if Instant::now() >= end {
            return None;
        }
        let phase_start = Instant::now();
        let until = end.min(Instant::now() + Duration::from_millis(ms));
        // A pool belongs to one parsed source. Lease by domain size so
        // concurrent queries cannot mutate a live solver or share assumptions.
        // Fresh encodings give both attempts stable variable order,
        // independent of earlier rows and their learned clauses.
        // Evict the idle size-12 solver before allocating an independent
        // replacement. Never disturb another worker's active lease.
        let prior = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
            .filter(|_| !private);
        let prior = prior.filter(|old| {
            if !source.adaptive {
                return true;
            }
            let overlap = relevant.iter().filter(|&&i| old.encoded[i]).count();
            let keep = useful(overlap, relevant.len(), old.encoded_count);
            if !keep {
                source.overlap_resets.fetch_add(1, Relaxed);
            }
            keep
        });
        let mut s = if let Some(mut old) = prior {
            debug_assert_eq!(old.n, d);
            if query == Query::Large {
                source.large_reused.fetch_add(1, Relaxed);
            }
            source.reused.fetch_add(1, Relaxed);
            old.end = until;
            old.b.cb_mut().0 = until;
            old
        } else {
            Search::new(d, axs.len(), until, source.compact)
        };
        // Every persistent constraint is an original axiom or a definition.
        // Old axioms may restrict the heuristic search. Failure never proves UNSAT.
        let before = s.cnf;
        let mut appended = 0;
        let mut retained = 0;
        for &i in &relevant {
            if s.encoded[i] {
                retained += 1;
                continue;
            }
            s.ax(n, &axs[i]);
            if s.cut {
                break;
            }
            s.encoded[i] = true;
            appended += 1;
        }
        if ordered && !s.cut {
            let labels = order_labels(source, &relevant, root, until);
            s.order_elements(&labels);
        }
        source.clauses.fetch_add(s.cnf - before, Relaxed);
        s.encoded_count += appended;
        source.appended.fetch_add(appended, Relaxed);
        source.retained.fetch_add(retained, Relaxed);
        if s.cut {
            // Never pool a partially emitted definition.
            source.encode.record(phase_start);
            continue;
        }
        // For expensive encodings keep most of the existing row budget
        // for two independent attempts on the larger domain.
        let until = if query == Query::Large && d == 8 && s.cnf >= 150_000 {
            dense = true;
            let (count, distinct) = role_demands(source, &relevant, root);
            // A single repeated role in a broad mix is a poor predictor.
            order_first = count > 0 && distinct * 4 <= count * 3;
            s.end = until.min(phase_start + Duration::from_millis(40));
            s.b.cb_mut().0 = s.end;
            s.end
        } else {
            until
        };
        let assumption_start = Instant::now();
        let root_lit = s.atom(root, 0, d);
        let (mut assumptions, base_len) = if let Some(classes) = &s.classes {
            query_literals(
                classes.iter().copied(),
                true,
                root_lit,
                root,
                &on,
                source,
                proven,
            )
        } else {
            let classes = s
                .vars
                .iter(d)
                .filter_map(|(t, i, j, v)| (j == d).then_some((t, i, v)));
            query_literals(classes, false, root_lit, root, &on, source, proven)
        };
        if dense && d == 8 && !order_first {
            let defined = relevant.iter().any(|&i| {
                let ax = &axs[i];
                n.v[ax.t] == "EquivalentClasses" && ax.a.iter().any(|x| x.t == root)
            });
            plain_definition = defined && assumptions.len() == base_len;
            implicit_targets =
                defined && !plain_definition && role_demands(source, &relevant, root).0 == 0;
        }
        if private {
            // No further incremental encoding on a private solver.
            // Retain only the atoms needed to decode a successful model.
            s.classes = None;
            s.existentials = hashbrown::HashMap::new();
            s.fillers = hashbrown::HashMap::new();
            s.encoded = Vec::new();
        }
        source.assumptions.record(assumption_start);
        source.encode.record(phase_start);
        if Instant::now() >= until {
            continue;
        }
        let encode_duration = phase_start.elapsed();
        let phase_start = Instant::now();
        let mut solved = s.b.solve_limited(&assumptions);
        let mut relaxed = false;
        if matches!(
            query,
            Query::Retry | Query::Local | Query::Large | Query::ParentWitness | Query::Regroup
        ) {
            // The core only suggests which optional exclusion to relax.
            // Keep the entire required prefix, at least one exclusion and
            // the original deadline. No negative result escapes this search.
            for _ in 0..6 {
                if solved != lbool::FALSE
                    || assumptions.len() <= base_len + 1
                    || Instant::now() >= until
                {
                    break;
                }
                let Some(offset) = assumptions[base_len..]
                    .iter()
                    .rposition(|lit| s.b.unsat_core_contains_var(lit.var()))
                else {
                    break;
                };
                assumptions.remove(base_len + offset);
                if query == Query::Retry {
                    source.relaxed.fetch_add(1, Relaxed);
                    relaxed = true;
                }
                solved = s.b.solve_limited(&assumptions);
            }
        }
        if matches!(query, Query::Label | Query::Local)
            && solved == lbool::FALSE
            && assumptions.len() > base_len
            && Instant::now() < until
        {
            solved = s.b.solve_limited(&assumptions[..base_len]);
        }
        source.solve.record(phase_start);
        let solve_duration = phase_start.elapsed();
        if s.queries == 0 {
            s.fresh_cost = encode_duration + solve_duration;
        }
        let retire = source.adaptive && overpriced(solve_duration, s.fresh_cost);
        if retire {
            source.cost_resets.fetch_add(1, Relaxed);
        }
        s.queries += 1;
        // Bound accumulated clauses, assumptions and learned state.
        let release = |state: Search| {
            if !private
                && !dense
                && !retire
                && state.queries < 64
                && state.cnf < 500_000
                && state.b.is_ok()
                && solved != lbool::UNDEF
            {
                *slot
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(state);
            }
        };
        if solved != lbool::TRUE {
            release(s);
            continue;
        }
        let decode_start = Instant::now();
        let mut model = Model {
            size: d,
            classes: HashMap::new(),
            edges: HashMap::new(),
            individuals: HashMap::new(),
        };
        for &individual in &source.asserted_individuals {
            model.individuals.insert(individual, 1);
        }
        for (name, i, j, lit) in s.vars.iter(d) {
            if s.b.value_lit(lit) == lbool::TRUE {
                if j == d {
                    *model.classes.entry(name).or_default() |= 1 << i;
                } else {
                    *model.edges.entry((name, i)).or_default() |= 1 << j;
                }
            }
        }
        release(s);
        source.decode.record(decode_start);
        if let Some(labels) = model.check(source, root, end) {
            if relaxed {
                source.recovered.fetch_add(1, Relaxed);
            }
            return Some(labels);
        }
    }
    None
}

#[cfg(test)]
pub(super) fn compare_cnf(source: &Source, [a, b, c, r]: [usize; 4]) {
    let end = Instant::now() + Duration::from_secs(30);
    for ax in &source.axioms {
        for compact in [false, true] {
            let mut s = Search::new(2, 1, end, compact);
            s.ax(&source.names, ax);
            assert!(!s.cut);
            // Fix every original atom, leaving only the auxiliary variables free.
            for bits in 0..1024u32 {
                let model = Model {
                    size: 2,
                    classes: HashMap::from([
                        (a, bits & 3),
                        (b, (bits >> 2) & 3),
                        (c, (bits >> 4) & 3),
                    ]),
                    edges: HashMap::from([((r, 0), (bits >> 6) & 3), ((r, 1), bits >> 8)]),
                    individuals: HashMap::new(),
                };
                let fixed: Vec<_> = s
                    .vars
                    .iter(2)
                    .map(|(t, i, j, lit)| {
                        let value = if j == 2 {
                            model.classes.get(&t).copied().unwrap_or(0) & (1 << i)
                        } else {
                            model.edges.get(&(t, i)).copied().unwrap_or(0) & (1 << j)
                        };
                        if value == 0 { !lit } else { lit }
                    })
                    .collect();
                let result = s.b.solve_limited(&fixed);
                assert!(result != lbool::UNDEF);
                assert_eq!(
                    result == lbool::TRUE,
                    model.evaluate(&source.names, ax),
                    "{compact} {bits} {ax:?}"
                );
            }
            if compact {
                let root = s.atom(a, 0, 2);
                for name in [a, b, c] {
                    for i in 0..2 {
                        s.atom(name, i, 2);
                    }
                }
                let mut on = vec![true; source.names.v.len()];
                on[c] = false;
                let ordered = s.classes.as_ref().expect("compact").iter().copied();
                let scan = s
                    .vars
                    .iter(2)
                    .filter_map(|(t, i, j, v)| (j == 2).then_some((t, i, v)));
                assert_eq!(
                    query_literals(ordered, true, root, a, &on, source, Some(&|_| false)),
                    query_literals(scan, false, root, a, &on, source, Some(&|_| false))
                );
            }
        }
    }
}

#[cfg(test)]
pub(super) fn compare_selection(s: &Source, stride: usize) {
    let n = &s.names;
    let axs = &s.axioms;
    let end = Instant::now() + Duration::from_secs(30);
    let index = Index::build(n, axs, Some(end)).expect("build index");
    assert!(Index::build(n, axs, Some(Instant::now())).is_none());
    let mut count = 0;
    let mut scan = Duration::ZERO;
    let mut indexed = Duration::ZERO;
    for &root in s.roots.iter().flatten().step_by(stride) {
        let start = Instant::now();
        let expected = Selection::scan(n, axs, Some(root), Some(end)).expect("scan");
        scan += start.elapsed();
        let start = Instant::now();
        let actual = index.query(n, axs, root, end).expect("query");
        indexed += start.elapsed();
        assert!(expected == actual, "selection differs for {}", n.v[root]);
        assert!(index.query(n, axs, root, Instant::now()).is_none());
        count += 1;
    }
    assert!(count > 0);
    println!("compared {count} roots, scan {scan:?}, indexed {indexed:?}");
}

#[cfg(test)]
pub(super) fn profile_encoding(source: &Source, root: usize) {
    let end = Instant::now() + Duration::from_secs(30);
    let active = Selection::scan(&source.names, &source.axioms, Some(root), Some(end))
        .expect("selection must finish before profiling");
    for size in [8, 12] {
        let start = Instant::now();
        let mut state = Search::new(size, source.axioms.len(), end, true);
        for index in active.indices() {
            state.ax(&source.names, &source.axioms[index]);
        }
        assert!(!state.cut);
        let elapsed = start.elapsed().as_micros();
        // Capacity of atom indexing only, excluding SAT state and definition caches.
        let bytes = state.vars.used.capacity() * std::mem::size_of::<usize>()
            + state.vars.literals.capacity() * std::mem::size_of::<Lit>()
            + state.vars.offsets.capacity() * std::mem::size_of::<[usize; 2]>();
        println!(
            "ENCODE {} {size} {} {elapsed} {bytes}",
            source.names.v[root], state.cnf
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_selection_preserves_source_order_and_partial_words() {
        let names = Names {
            v: vec!["DisjointClasses".into(), "<A>".into(), "<B>".into()],
            ..Names::default()
        };
        let mut selected = Selection {
            on: vec![true; 3],
            active: vec![0; 4],
        };
        let ax = Expr {
            t: 0,
            a: vec![Expr { t: 1, a: vec![] }, Expr { t: 2, a: vec![] }],
        };
        for id in [195, 64, 63, 0, 192, 63] {
            selected.consider(&names, id, &ax, &mut |_| unreachable!());
        }
        assert_eq!(
            selected.indices().collect::<Vec<_>>(),
            [0, 63, 64, 192, 195]
        );
        assert!(!selected.contains(65));
    }

    #[test]
    fn page_coordinates_and_arities_do_not_alias() {
        for size in [2, 8, 12, 16] {
            let mut state = Search::new(size, 0, Instant::now() + Duration::from_secs(2), true);
            let last = size - 1;
            let cells = [
                (42, last, last),
                (42, last, size),
                (42, 0, last),
                (42, last, 0),
                (0, 0, size),
                (5000, 0, 0),
            ];
            let allocated = cells.map(|(name, i, j)| state.atom(name, i, j));
            let decoded: Vec<_> = state.vars.iter(size).collect();
            assert_eq!(decoded.len(), cells.len());
            for ((name, i, j), lit) in cells.into_iter().zip(allocated) {
                assert_eq!(state.atom(name, i, j), lit);
                assert!(decoded.contains(&(name, i, j, lit)));
            }
        }
    }

    #[test]
    fn existential_reuse_respects_role_filler_and_subject() {
        let names = Names {
            v: vec!["<r>".into(), "<s>".into(), "<A>".into(), "<B>".into()],
            ..Names::default()
        };
        let first = Expr { t: 2, a: vec![] };
        let second = Expr { t: 3, a: vec![] };
        let mut state = Search::new(8, 0, Instant::now() + Duration::from_secs(2), true);
        let value = state.exists(&names, 0, &first, 0);
        let count = state.cnf;
        assert_eq!(value, state.exists(&names, 0, &first, 0));
        assert_eq!(state.cnf, count);
        assert_ne!(value, state.exists(&names, 1, &first, 0));
        assert_ne!(value, state.exists(&names, 0, &second, 0));
        assert_ne!(value, state.exists(&names, 0, &first, 1));
    }

    #[test]
    fn ordering_ignores_root_and_only_breaks_ties_on_equal_prefixes() {
        let mut state = Search::new(3, 0, Instant::now() + Duration::from_secs(5), true);
        state.order_elements(&[4, 5]);
        for bits in 0..64 {
            let mut fixed = vec![];
            for element in 0..3 {
                for col in 0..2 {
                    let lit = state.atom(4 + col, element, 3);
                    fixed.push(if bits & (2 << (element * 2)) >> col == 0 {
                        !lit
                    } else {
                        lit
                    });
                }
            }
            let left = (bits >> 2) & 3;
            let right = (bits >> 4) & 3;
            let result = state.b.solve_limited(&fixed);
            assert_eq!(
                result,
                if left >= right {
                    lbool::TRUE
                } else {
                    lbool::FALSE
                }
            );
        }
    }

    #[test]
    fn pinned_element_can_block_ordering_without_blocking_ordinary_retry() {
        let mut source = super::super::tests::fixture(
            "SubClassOf(:A ObjectMinCardinality(9 :r :A))
             SubClassOf(:A ObjectSomeValuesFrom(:r :B))
             SubClassOf(:A ObjectSomeValuesFrom(:r :C))
             ClassAssertion(ObjectComplementOf(:A) :fixed)",
        )
        .expect("supported fixture");
        let root = source.names.m["<http://ex/A>"];
        let relevant: Vec<_> = (0..source.axioms.len()).collect();
        assert_eq!(role_demands(&source, &relevant, root), (2, 1));
        // Simulate a large leased solver without generating padding axioms.
        source.adaptive = false;
        let end = Instant::now() + Duration::from_secs(3);
        let mut seed = Search::new(8, source.axioms.len(), end, true);
        seed.cnf = 150_000;
        *source.solvers[8].lock().expect("slot") = Some(seed);
        *source.solvers[12].lock().expect("slot") =
            Some(Search::new(12, source.axioms.len(), end, true));
        // Element 1 is not A. Ordering by A first therefore rules out
        // every A after it, yet nine A elements are required.
        let class = source.ids[&root];
        assert!(source.large_row(class, end, |_| true).is_some());
        assert!(source.cached(class).is_some());
        assert!(source.solvers[8].lock().expect("slot").is_none());
        assert!(source.solvers[12].lock().expect("slot").is_none());
    }

    #[test]
    fn adaptive_boundaries() {
        assert!(useful(5, 10, 7));
        assert!(!useful(4, 10, 7));
        assert!(!useful(5, 5, 11));
        assert!(!overpriced(
            Duration::from_micros(500),
            Duration::from_micros(50)
        ));
        assert!(overpriced(
            Duration::from_micros(501),
            Duration::from_micros(50)
        ));
        assert!(!overpriced(
            Duration::from_millis(8),
            Duration::from_millis(4)
        ));
        assert!(overpriced(
            Duration::from_millis(9),
            Duration::from_millis(4)
        ));
    }
}
