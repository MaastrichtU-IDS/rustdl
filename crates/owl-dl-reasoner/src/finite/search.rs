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
pub(super) struct Search {
    // Append only, in solver variable order. No role atoms or auxiliaries.
    classes: Option<Vec<(usize, usize, Lit)>>,
    encoded: Vec<bool>,
    encoded_count: usize,
    fresh_cost: Duration,
    queries: usize,
    b: Solver<Deadline>,
    yes: Lit,
    vars: HashMap<(usize, usize, usize), Lit>,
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
            vars: HashMap::new(),
            n: d,
            cnf: 0,
            encoded: vec![false; count],
            encoded_count: 0,
            fresh_cost: Duration::ZERO,
            queries: 0,
        };
        fresh.add(vec![yes]);
        fresh
    }

    fn var(&mut self) -> Lit {
        Lit::new(self.b.new_var_default(), true)
    }
    fn add(&mut self, mut x: Vec<Lit>) {
        self.cnf += 1;
        if self.cnf > 2_000_000 || self.cnf.is_multiple_of(1024) && Instant::now() >= self.end {
            self.cut = true;
        }
        if self.cut {
            return;
        }
        self.b.add_clause_reuse(&mut x);
    }
    fn atom(&mut self, r: usize, i: usize, j: usize) -> Lit {
        if let Some(&v) = self.vars.get(&(r, i, j)) {
            return v;
        }
        let v = self.var();
        self.vars.insert((r, i, j), v);
        if j == self.n
            && let Some(classes) = &mut self.classes
        {
            classes.push((r, i, v));
        }
        v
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
            self.add(vec![!x, *l]);
            *l = !*l;
        }
        a.push(x);
        self.add(a);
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
                let value = self.exp(names, filler, j);
                self.and(vec![edge, value])
            })
            .collect()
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
                clause.extend(self.witnesses(names, rhs.a[0].t, &rhs.a[1], i));
            }
            _ => clause.push(self.exp(names, rhs, i)),
        }
        self.add(clause);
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
                    let choices = self.witnesses(names, args[off].t, &args[off + 1], i);
                    let any = self.or(choices);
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
                    let witness = self.and(vec![edge, filler]);
                    for count in (1..=threshold).rev() {
                        let t = self.and(vec![witness, dp[count - 1]]);
                        dp[count] = self.or(vec![dp[count], t]);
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
        let args = &axiom.a;
        let op = names.v[axiom.t].as_str();
        let size = self.n;
        if op == "ClassAssertion" {
            let l = self.exp(names, &args[0], 1.min(size - 1));
            self.add(vec![l]);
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
                                self.add(vec![!terms[k], !terms[j]]);
                            }
                        } else {
                            self.add(vec![!terms[0], terms[j]]);
                            if op == "EquivalentClasses" {
                                self.add(vec![terms[0], !terms[j]]);
                            }
                        }
                    }
                }
                "IrreflexiveObjectProperty" => {
                    let role = self.edge(names, args[0].t, i, i);
                    self.add(vec![!role]);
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
                                self.add(vec![!premise, !consequence, implied]);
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
                        self.add(vec![!premise, consequence]);
                        if op == "InverseObjectProperties" || op == "EquivalentObjectProperties" {
                            self.add(vec![premise, !consequence]);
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
    active: Vec<bool>,
}
impl Selection {
    fn consider(&mut self, n: &Names, i: usize, e: &Expr, notify: &mut impl FnMut(usize)) {
        if self.active[i] {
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
            self.active[i] = true;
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
            active: vec![false; axs.len()],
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
            if base.active[i] {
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
    let Some(Selection { on, active }) = selected else {
        source.select.record(start);
        return None;
    };
    let relevant: Vec<_> = active
        .iter()
        .enumerate()
        .filter_map(|(i, &flag)| flag.then_some(i))
        .collect();
    source.select.record(start);
    // Keep distinct domain sizes in distinct solver slots.
    let schedule: &[(usize, u64)] = if query == Query::Local {
        &[(4, 50), (6, 100)]
    } else if query == Query::Large {
        // Keep a cheap first attempt, then spend the remaining allowance
        // on one larger domain. Avoid retaining two intermediate CNFs.
        &[(8, 145), (12, 255)]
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
    for &(d, ms) in schedule {
        let slot = &source.solvers[d];
        if Instant::now() >= end {
            return None;
        }
        let phase_start = Instant::now();
        let until = end.min(Instant::now() + Duration::from_millis(ms));
        // A pool belongs to one parsed source. Lease by domain size so
        // concurrent queries cannot mutate a live solver or share assumptions.
        let prior = slot
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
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
        source.clauses.fetch_add(s.cnf - before, Relaxed);
        s.encoded_count += appended;
        source.appended.fetch_add(appended, Relaxed);
        source.retained.fetch_add(retained, Relaxed);
        if s.cut {
            // Never pool a partially emitted definition.
            source.encode.record(phase_start);
            continue;
        }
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
                .iter()
                .filter_map(|(&(t, i, j), &v)| (j == d).then_some((t, i, v)));
            query_literals(classes, false, root_lit, root, &on, source, proven)
        };
        source.assumptions.record(assumption_start);
        source.encode.record(phase_start);
        if Instant::now() >= until {
            continue;
        }
        let encode_duration = phase_start.elapsed();
        let phase_start = Instant::now();
        let mut solved = s.b.solve_limited(&assumptions);
        let mut relaxed = false;
        if matches!(query, Query::Retry | Query::Local | Query::Large) {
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
            if !retire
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
        for ax in axs {
            if n.v[ax.t] == "ClassAssertion" {
                model.individuals.insert(ax.a[1].t, 1);
            }
        }
        for (&(name, i, j), &lit) in &s.vars {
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
                    .iter()
                    .map(|(&(t, i, j), &lit)| {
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
                    .iter()
                    .filter_map(|(&(t, i, j), &v)| (j == 2).then_some((t, i, v)));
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
mod tests {
    use super::*;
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
