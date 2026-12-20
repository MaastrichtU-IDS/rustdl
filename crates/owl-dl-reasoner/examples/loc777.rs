//! exp/777 — locality-based reclassification experiment harness (issue #777).
//! Experiment branch only; not for merge.
//!
//! Modes:
//!   loc777 selftest
//!   loc777 census <file>                       (index stats only)
//!   loc777 heldout <file> <tag> <n_single> <n_b10> <n_b100> [n_b1000] [reps]
//!   loc777 release <old.ofn> <new.ofn> <tag> [reps]
#![allow(unsafe_code, clippy::all, clippy::pedantic, unreachable_pub)]

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::{
    Build, ClassExpression as CE, Component, MutableOntology, ObjectPropertyExpression, RcStr,
    SubObjectPropertyExpression,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::justify::{component_entities, extract_bot_module, logical_axioms};
use owl_dl_reasoner::{Classification, classify_with_budget};

type Onto = SetOntology<RcStr>;
type Comp = Component<RcStr>;

// ---------- clocks ----------
#[repr(C)]
struct Timespec {
    tv_sec: i64,
    tv_nsec: i64,
}
unsafe extern "C" {
    fn clock_gettime(clk: i32, ts: *mut Timespec) -> i32;
}
/// Process CPU time (all threads), seconds. CLOCK_PROCESS_CPUTIME_ID = 2 on Linux.
fn cpu() -> f64 {
    let mut ts = Timespec { tv_sec: 0, tv_nsec: 0 };
    let rc = unsafe { clock_gettime(2, &mut ts) };
    assert_eq!(rc, 0);
    ts.tv_sec as f64 + ts.tv_nsec as f64 * 1e-9
}
#[derive(Clone, Copy)]
struct Clk(f64, Instant);
fn tick() -> Clk {
    Clk(cpu(), Instant::now())
}
impl Clk {
    fn lap(&self) -> (f64, f64) {
        (cpu() - self.0, self.1.elapsed().as_secs_f64())
    }
}
fn peak_rss_kb() -> u64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            s.lines().find(|l| l.starts_with("VmHWM:")).and_then(|l| {
                l.split_whitespace().nth(1).and_then(|v| v.parse().ok())
            })
        })
        .unwrap_or(0)
}

// ---------- tiny deterministic rng ----------
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn sample(&mut self, pool: &[u32], k: usize) -> Vec<u32> {
        let mut v = pool.to_vec();
        let k = k.min(v.len());
        for i in 0..k {
            let j = i + self.below(v.len() - i);
            v.swap(i, j);
        }
        v.truncate(k);
        v
    }
}

// ---------- locality triggers ----------
const TOP_OP: &str = "http://www.w3.org/2002/07/owl#topObjectProperty";
const BOT_OP: &str = "http://www.w3.org/2002/07/owl#bottomObjectProperty";
const TOP_DP: &str = "http://www.w3.org/2002/07/owl#topDataProperty";
const BOT_DP: &str = "http://www.w3.org/2002/07/owl#bottomDataProperty";
const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
fn always_in(iri: &str) -> bool {
    iri == TOP_OP || iri == BOT_OP || iri == TOP_DP || iri == BOT_DP || iri == THING
}

/// A monotone DNF over IRIs: the expression is NOT provably ⊥ under ⊥-locality
/// w.r.t. Σ iff some conjunct's IRIs are all in Σ. `vec![vec![]]` = always
/// non-⊥; `vec![]` = always ⊥. Conservative: anything not understood is "true".
type Dnf = Vec<Vec<String>>;
fn d_true() -> Dnf {
    vec![vec![]]
}
fn d_sym(s: &str) -> Dnf {
    if always_in(s) { d_true() } else { vec![vec![s.to_string()]] }
}
fn d_and(a: Dnf, b: &Dnf) -> Dnf {
    let mut out = Vec::new();
    for x in &a {
        for y in b {
            let mut z = x.clone();
            z.extend(y.iter().cloned());
            z.sort();
            z.dedup();
            out.push(z);
            if out.len() > 64 {
                return d_true(); // cap: conservative
            }
        }
    }
    out
}
fn ope_iri(o: &ObjectPropertyExpression<RcStr>) -> &str {
    match o {
        ObjectPropertyExpression::ObjectProperty(p)
        | ObjectPropertyExpression::InverseObjectProperty(p) => p.0.as_ref(),
    }
}
fn nonbot(ce: &CE<RcStr>) -> Dnf {
    match ce {
        CE::Class(c) => {
            let iri: &str = c.0.as_ref();
            if iri == NOTHING { vec![] } else { d_sym(iri) }
        }
        CE::ObjectIntersectionOf(cs) => {
            let mut acc = d_true();
            for c in cs {
                acc = d_and(acc, &nonbot(c));
            }
            acc
        }
        CE::ObjectUnionOf(cs) => {
            let mut acc = Vec::new();
            for c in cs {
                acc.extend(nonbot(c));
            }
            if acc.len() > 64 { d_true() } else { acc }
        }
        CE::ObjectSomeValuesFrom { ope, bce } => d_and(d_sym(ope_iri(ope)), &nonbot(bce)),
        CE::ObjectHasValue { ope, .. } | CE::ObjectHasSelf(ope) => d_sym(ope_iri(ope)),
        CE::ObjectMinCardinality { n, ope, bce } | CE::ObjectExactCardinality { n, ope, bce } => {
            if *n >= 1 { d_and(d_sym(ope_iri(ope)), &nonbot(bce)) } else { d_true() }
        }
        CE::DataSomeValuesFrom { dp, .. } | CE::DataHasValue { dp, .. } => d_sym(dp.0.as_ref()),
        CE::DataMinCardinality { n, dp, .. } | CE::DataExactCardinality { n, dp, .. } => {
            if *n >= 1 { d_sym(dp.0.as_ref()) } else { d_true() }
        }
        _ => d_true(),
    }
}
fn is_thing(ce: &CE<RcStr>) -> bool {
    matches!(ce, CE::Class(c) if { let i: &str = c.0.as_ref(); i == THING })
}
/// Triggers of an axiom: it is NOT ⊥-local w.r.t. Σ iff some trigger ⊆ Σ.
/// Never less conservative than `justify::is_bot_local` (cross-checked by
/// `crosscheck`): an axiom that function keeps, this keeps.
fn triggers(c: &Comp) -> Dnf {
    use Component as C;
    let one = |s: &str| d_sym(s);
    match c {
        C::SubClassOf(a) => {
            if is_thing(&a.sup) { vec![] } else { nonbot(&a.sub) }
        }
        C::EquivalentClasses(a) => {
            let mut acc = Vec::new();
            for x in &a.0 {
                acc.extend(nonbot(x));
            }
            acc
        }
        C::DisjointClasses(a) => {
            let ds: Vec<Dnf> = a.0.iter().map(nonbot).collect();
            let mut acc = Vec::new();
            if ds.len() <= 12 {
                for i in 0..ds.len() {
                    for j in i + 1..ds.len() {
                        acc.extend(d_and(ds[i].clone(), &ds[j]));
                    }
                }
            } else {
                for d in ds {
                    acc.extend(d);
                }
            }
            acc
        }
        C::SubObjectPropertyOf(a) => match &a.sub {
            SubObjectPropertyExpression::ObjectPropertyExpression(o) => one(ope_iri(o)),
            SubObjectPropertyExpression::ObjectPropertyChain(ch) => {
                let mut acc = d_true();
                for o in ch {
                    acc = d_and(acc, &one(ope_iri(o)));
                }
                acc
            }
        },
        C::ObjectPropertyDomain(a) => {
            if is_thing(&a.ce) { vec![] } else { one(ope_iri(&a.ope)) }
        }
        C::ObjectPropertyRange(a) => {
            if is_thing(&a.ce) { vec![] } else { one(ope_iri(&a.ope)) }
        }
        C::DataPropertyDomain(a) => {
            if is_thing(&a.ce) { vec![] } else { one(a.dp.0.as_ref()) }
        }
        C::FunctionalObjectProperty(a) => one(ope_iri(&a.0)),
        C::InverseFunctionalObjectProperty(a) => one(ope_iri(&a.0)),
        C::TransitiveObjectProperty(a) => one(ope_iri(&a.0)),
        C::SymmetricObjectProperty(a) => one(ope_iri(&a.0)),
        C::AsymmetricObjectProperty(a) => one(ope_iri(&a.0)),
        C::IrreflexiveObjectProperty(a) => one(ope_iri(&a.0)),
        C::FunctionalDataProperty(a) => one(a.0.0.as_ref()),
        C::DataPropertyRange(a) => one(a.dp.0.as_ref()),
        C::SubDataPropertyOf(a) => one(a.sub.0.as_ref()),
        C::InverseObjectProperties(a) => {
            let mut acc = one(a.0.0.as_ref());
            acc.extend(one(a.1.0.as_ref()));
            acc
        }
        C::EquivalentObjectProperties(a) => a.0.iter().flat_map(|p| one(ope_iri(p))).collect(),
        C::DisjointObjectProperties(a) => a.0.iter().flat_map(|p| one(ope_iri(p))).collect(),
        C::EquivalentDataProperties(a) => a.0.iter().flat_map(|p| one(p.0.as_ref())).collect(),
        C::DisjointDataProperties(a) => a.0.iter().flat_map(|p| one(p.0.as_ref())).collect(),
        _ => d_true(), // ABox, HasKey, DisjointUnion, reflexive, datatype defs, rules: global
    }
}
fn kind(c: &Comp) -> &'static str {
    use Component as C;
    match c {
        C::SubClassOf(_) => "SubClassOf",
        C::EquivalentClasses(_) => "EquivalentClasses",
        C::DisjointClasses(_) => "DisjointClasses",
        C::SubObjectPropertyOf(_) => "SubObjectPropertyOf",
        C::ObjectPropertyDomain(_) => "ObjectPropertyDomain",
        C::ObjectPropertyRange(_) => "ObjectPropertyRange",
        C::TransitiveObjectProperty(_) => "TransitiveObjectProperty",
        C::InverseObjectProperties(_) => "InverseObjectProperties",
        C::ClassAssertion(_) => "ClassAssertion",
        _ => "Other",
    }
}
fn decl_entity(c: &Comp) -> Option<&str> {
    use Component as C;
    match c {
        C::DeclareClass(d) => Some(d.0.0.as_ref()),
        C::DeclareObjectProperty(d) => Some(d.0.0.as_ref()),
        C::DeclareDataProperty(d) => Some(d.0.0.as_ref()),
        C::DeclareNamedIndividual(d) => Some(d.0.0.as_ref()),
        C::DeclareDatatype(d) => Some(d.0.0.as_ref()),
        _ => None,
    }
}

// ---------- store ----------
#[derive(Default)]
struct Store {
    syms: HashMap<String, u32>,
    names: Vec<String>,
    comps: Vec<Comp>,
    sig: Vec<Vec<u32>>,
    trig: Vec<Vec<Vec<u32>>>,
    by_primary: Vec<Vec<(u32, u16)>>,
    globals: Vec<u32>,
    active: Vec<bool>,
    decls: Vec<Vec<Comp>>, // per symbol
    decl_active: Vec<bool>,
    freq: Vec<u32>,
    ax_index: HashMap<Comp, u32>,
}
impl Store {
    fn sym(&mut self, s: &str) -> u32 {
        if let Some(&i) = self.syms.get(s) {
            return i;
        }
        let i = self.names.len() as u32;
        self.syms.insert(s.to_string(), i);
        self.names.push(s.to_string());
        self.by_primary.push(Vec::new());
        self.decls.push(Vec::new());
        self.decl_active.push(false);
        self.freq.push(0);
        i
    }
    /// Add a logical axiom (inactive). Returns its id (deduplicated).
    fn add_axiom(&mut self, c: Comp) -> u32 {
        if let Some(&i) = self.ax_index.get(&c) {
            return i;
        }
        let id = self.comps.len() as u32;
        let mut sig: Vec<u32> = component_entities(&c).iter().map(|s| self.sym(s)).collect();
        sig.sort_unstable();
        sig.dedup();
        for &s in &sig {
            self.freq[s as usize] += 1;
        }
        let dnf = triggers(&c);
        let mut tr: Vec<Vec<u32>> = Vec::new();
        for t in dnf {
            let mut v: Vec<u32> = t.iter().map(|s| self.sym(s)).collect();
            v.sort_unstable();
            v.dedup();
            tr.push(v);
        }
        tr.sort();
        tr.dedup();
        if tr.iter().any(Vec::is_empty) {
            tr = vec![vec![]];
        }
        self.ax_index.insert(c.clone(), id);
        self.comps.push(c);
        self.sig.push(sig);
        self.trig.push(tr);
        self.active.push(false);
        id
    }
    /// Build the static primary index (call once after all axioms are added).
    fn build_index(&mut self) {
        for v in &mut self.by_primary {
            v.clear();
        }
        self.globals.clear();
        for ax in 0..self.comps.len() {
            for (ti, t) in self.trig[ax].iter().enumerate() {
                if t.is_empty() {
                    self.globals.push(ax as u32);
                } else {
                    let p = *t.iter().min_by_key(|&&s| (self.freq[s as usize], s)).unwrap();
                    self.by_primary[p as usize].push((ax as u32, ti as u16));
                }
            }
        }
    }
    fn primary(&self, t: &[u32]) -> u32 {
        *t.iter().min_by_key(|&&s| (self.freq[s as usize], s)).unwrap()
    }
    fn n_active(&self) -> usize {
        self.active.iter().filter(|b| **b).count()
    }
}

struct Work {
    stamp_sym: Vec<u32>,
    stamp_ax: Vec<u32>,
    generation: u32,
    pending: HashMap<u32, Vec<(u32, u16)>>,
    queue: Vec<u32>,
    steps: u64,
}
impl Work {
    fn new(st: &Store) -> Self {
        Self {
            stamp_sym: vec![0; st.names.len()],
            stamp_ax: vec![0; st.comps.len()],
            generation: 0,
            pending: HashMap::new(),
            queue: Vec::new(),
            steps: 0,
        }
    }
}
/// ⊥-locality module of `seeds` over the ACTIVE axioms. Pushes fired axiom ids
/// to `out_ax` and the module signature (seeds included) to `out_sig`.
fn module(st: &Store, w: &mut Work, seeds: &[u32], out_ax: &mut Vec<u32>, out_sig: &mut Vec<u32>) {
    w.generation += 1;
    let g = w.generation;
    w.pending.clear();
    w.queue.clear();
    macro_rules! add_sym {
        ($s:expr) => {{
            let s = $s;
            if w.stamp_sym[s as usize] != g {
                w.stamp_sym[s as usize] = g;
                out_sig.push(s);
                w.queue.push(s);
            }
        }};
    }
    macro_rules! fire {
        ($ax:expr) => {{
            let ax = $ax;
            if st.active[ax as usize] && w.stamp_ax[ax as usize] != g {
                w.stamp_ax[ax as usize] = g;
                out_ax.push(ax);
                for &s in &st.sig[ax as usize] {
                    add_sym!(s);
                }
            }
        }};
    }
    for &ax in &st.globals {
        fire!(ax);
    }
    for &s in seeds {
        add_sym!(s);
    }
    while let Some(s) = w.queue.pop() {
        let pend = w.pending.remove(&s).unwrap_or_default();
        for &(ax, ti) in st.by_primary[s as usize].iter().chain(pend.iter()) {
            w.steps += 1;
            if !st.active[ax as usize] || w.stamp_ax[ax as usize] == g {
                continue;
            }
            let t = &st.trig[ax as usize][ti as usize];
            match t.iter().find(|&&x| w.stamp_sym[x as usize] != g) {
                None => fire!(ax),
                Some(&missing) => w.pending.entry(missing).or_default().push((ax, ti)),
            }
        }
    }
}

// ---------- canonical results ----------
#[derive(Clone, PartialEq, Eq, Debug)]
struct Flags {
    inconsistent: bool,
    pure_el: bool,
    complete: bool,
    cuts: bool,
    trusted_sat: bool,
    cons_undet: bool,
    hier_blind: bool,
    dropped: bool,
    universal_role: bool,
    data_split: bool,
    prep_timed_out: bool,
}
impl Flags {
    fn of(c: &Classification) -> Self {
        let s = c.stats();
        Self {
            inconsistent: s.inconsistent,
            pure_el: s.pure_el_mode,
            complete: c.completeness_guaranteed(),
            cuts: s.timed_out_pairs
                + s.cut_unsat_probes
                + s.depth_capped_pairs
                + s.no_verdict_pairs
                + s.diverged_tail_skips
                + s.stall_tail_skips
                > 0,
            trusted_sat: s.trusted_sat_refutations() > 0,
            cons_undet: s.consistency_undetermined,
            hier_blind: s.wedge_hierarchy_blind,
            dropped: !s.dropped.is_empty(),
            universal_role: s.universal_role_ordinary,
            data_split: s.data_case_split_risk,
            prep_timed_out: s.prep_timed_out,
        }
    }
    fn clean(&self) -> bool {
        !self.inconsistent
            && self.pure_el
            && self.complete
            && !self.cuts
            && !self.trusted_sat
            && !self.cons_undet
            && !self.hier_blind
            && !self.dropped
            && !self.universal_role
            && !self.data_split
            && !self.prep_timed_out
    }
}
/// Row of a subject: `None` = unsatisfiable, else ascending symbol ids of its
/// satisfiable supers (reflexive entry included).
type Row = Option<Vec<u32>>;
/// Canonical result: subject symbol → row.
type Canon = HashMap<u32, Row>;
fn canon(c: &Classification, st: &Store) -> Canon {
    let cls = c.classes();
    let map: Vec<u32> = cls
        .iter()
        .map(|s| *st.syms.get(s).unwrap_or_else(|| panic!("class {s} not interned")))
        .collect();
    let mut out = Canon::with_capacity(cls.len());
    for i in 0..cls.len() {
        let row = c.exp777_row(i).map(|r| {
            let mut v: Vec<u32> = r.iter().map(|&j| map[j as usize]).collect();
            v.sort_unstable();
            v
        });
        out.insert(map[i], row);
    }
    out
}
fn pairs(c: &Canon) -> u64 {
    c.values().map(|r| r.as_ref().map_or(0, |v| v.len() as u64)).sum()
}
fn diff_count(a: &Canon, b: &Canon) -> (usize, Vec<u32>) {
    let mut n = 0;
    let mut ex = Vec::new();
    for (k, v) in a {
        if b.get(k) != Some(v) {
            n += 1;
            if ex.len() < 5 {
                ex.push(*k);
            }
        }
    }
    for k in b.keys() {
        if !a.contains_key(k) {
            n += 1;
            if ex.len() < 5 {
                ex.push(*k);
            }
        }
    }
    (n, ex)
}
/// Pairs (sub, sup) present in `fresh` but missing from `got`.
fn lost_pairs(fresh: &Canon, got: &Canon) -> u64 {
    let mut lost = 0u64;
    for (k, v) in fresh {
        match (v, got.get(k)) {
            (Some(f), Some(Some(g))) => {
                lost += f.iter().filter(|x| g.binary_search(x).is_err()).count() as u64;
            }
            (Some(f), None) => lost += f.len() as u64,
            (Some(_), Some(None)) => {}
            (None, Some(None)) => {}
            (None, _) => lost += 1,
        }
    }
    lost
}
fn equiv_groups(c: &Canon, only: &[u32]) -> Vec<Vec<u32>> {
    let mut out = Vec::new();
    for &x in only {
        if let Some(Some(r)) = c.get(&x) {
            let mut g: Vec<u32> = r
                .iter()
                .copied()
                .filter(|y| matches!(c.get(y), Some(Some(ry)) if ry.binary_search(&x).is_ok()))
                .collect();
            g.sort_unstable();
            out.push(g);
        }
    }
    out
}
fn direct_from_rows(c: &Canon, x: u32) -> Option<Vec<u32>> {
    let r = c.get(&x)?.as_ref()?;
    let strict: Vec<u32> = r
        .iter()
        .copied()
        .filter(|&y| y != x && !matches!(c.get(&y), Some(Some(ry)) if ry.binary_search(&x).is_ok()))
        .collect();
    let mut out: Vec<u32> = strict
        .iter()
        .copied()
        .filter(|&y| {
            !strict.iter().any(|&z| {
                z != y
                    && matches!(c.get(&z), Some(Some(rz)) if rz.binary_search(&y).is_ok())
                    && !matches!(c.get(&y), Some(Some(ry)) if ry.binary_search(&z).is_ok())
            })
        })
        .collect();
    out.sort_unstable();
    Some(out)
}

// ---------- session ----------
struct Session {
    st: Store,
    build: Build<RcStr>,
    w: Work,
    subjects: Vec<u32>,
    is_subject: Vec<bool>,
    s_of: Vec<Vec<u32>>, // per symbol (subjects only): sorted module signature
    s_empty: Vec<u32>,
    rows: Canon,
    flags: Flags,
}
const TIMEOUT: Duration = Duration::from_millis(5);
fn run_classify(o: &Onto) -> Classification {
    classify_with_budget(o, Some(TIMEOUT), None).expect("classify")
}
fn onto_of(st: &Store, axs: impl Iterator<Item = u32>, decl_syms: Option<&[u32]>) -> Onto {
    let mut o = Onto::new();
    match decl_syms {
        None => {
            for (s, ds) in st.decls.iter().enumerate() {
                if st.decl_active[s] {
                    for d in ds {
                        o.insert(d.clone());
                    }
                }
            }
        }
        Some(syms) => {
            for &s in syms {
                if st.decl_active[s as usize] {
                    for d in &st.decls[s as usize] {
                        o.insert(d.clone());
                    }
                }
            }
        }
    }
    for ax in axs {
        o.insert(st.comps[ax as usize].clone());
    }
    o
}
fn full_onto(st: &Store) -> Onto {
    onto_of(st, (0..st.comps.len() as u32).filter(|&a| st.active[a as usize]), None)
}

#[derive(Default, Clone)]
struct Phases {
    detect: f64,
    extract: f64,
    prepare: f64,
    classify: f64,
    merge: f64,
    fresh_fallback: f64,
    total_cpu: f64,
    total_wall: f64,
}
struct Plan {
    affected: Vec<u32>,
    module_ax: Vec<u32>,
    new_s: Vec<Vec<u32>>,
    new_s_empty: Vec<u32>,
    new_rows: Vec<(u32, Row)>,
    removed_subjects: Vec<u32>,
    fallback: Option<String>,
    fresh: Option<(Canon, Flags)>,
    guard_failures: Vec<String>,
    ph: Phases,
    module_classes: usize,
}
#[derive(Clone, Copy, PartialEq)]
enum Sabotage {
    None,
    /// Non-closed module (the seeds' own one-hop axioms) and replace every row
    /// the module run emits (the KM 9,227-pair shape).
    ShallowReplaceAll,
}

impl Session {
    /// Compute `S_X` for the given subjects over the active axioms.
    fn index_subjects(&mut self, xs: &[u32]) -> u64 {
        let mut total = 0u64;
        let mut ax = Vec::new();
        for &x in xs {
            ax.clear();
            let mut sig = Vec::new();
            module(&self.st, &mut self.w, &[x], &mut ax, &mut sig);
            sig.sort_unstable();
            total += sig.len() as u64;
            self.s_of[x as usize] = sig;
        }
        total
    }
    fn index_empty(&mut self) {
        let mut ax = Vec::new();
        let mut sig = Vec::new();
        module(&self.st, &mut self.w, &[], &mut ax, &mut sig);
        sig.sort_unstable();
        self.s_empty = sig;
    }
    fn set_subjects(&mut self, canon: &Canon) {
        self.is_subject = vec![false; self.st.names.len()];
        self.subjects = canon.keys().copied().collect();
        self.subjects.sort_unstable();
        for &x in &self.subjects {
            self.is_subject[x as usize] = true;
        }
        self.s_of.resize(self.st.names.len(), Vec::new());
    }
    /// Subjects X with some trigger of some axiom in `axs` ⊆ S_X (current index).
    /// `Err` if one of the axioms is global w.r.t. S_∅.
    fn affected_by(&self, axs: &[u32]) -> Result<Vec<u32>, String> {
        let st = &self.st;
        let mut prim: HashMap<u32, Vec<&Vec<u32>>> = HashMap::new();
        for &ax in axs {
            for t in &st.trig[ax as usize] {
                if t.iter().all(|s| self.s_empty.binary_search(s).is_ok()) {
                    return Err(format!("global_delta:{}", kind(&st.comps[ax as usize])));
                }
                prim.entry(st.primary(t)).or_default().push(t);
            }
        }
        let mut mark = vec![false; st.names.len()];
        for &p in prim.keys() {
            mark[p as usize] = true;
        }
        let mut out = Vec::new();
        for &x in &self.subjects {
            let sx = &self.s_of[x as usize];
            let hit = sx.iter().any(|&s| {
                mark[s as usize]
                    && prim[&s].iter().any(|t| t.iter().all(|y| sx.binary_search(y).is_ok()))
            });
            if hit {
                out.push(x);
            }
        }
        Ok(out)
    }

    /// Plan an update: `adds`/`removes` are axiom ids (adds currently inactive,
    /// removes currently active); `new_subjects` are class symbols entering the
    /// reported signature, `gone_subjects` those leaving it. `new_full` is the
    /// full new revision (for fallback only). Leaves the store mask at the NEW
    /// revision; the caller commits or calls `revert_mask`.
    #[allow(clippy::too_many_arguments)]
    fn plan(
        &mut self,
        adds: &[u32],
        removes: &[u32],
        new_subjects: &[u32],
        gone_subjects: &[u32],
        decl_on: &[u32],
        decl_off: &[u32],
        new_full: &Onto,
        sabotage: Sabotage,
        allow_fallback_fresh: bool,
    ) -> Plan {
        let t_all = tick();
        let mut ph = Phases::default();
        let mut p = Plan {
            affected: Vec::new(),
            module_ax: Vec::new(),
            new_s: Vec::new(),
            new_s_empty: Vec::new(),
            new_rows: Vec::new(),
            removed_subjects: gone_subjects.to_vec(),
            fallback: None,
            fresh: None,
            guard_failures: Vec::new(),
            ph: Phases::default(),
            module_classes: 0,
        };
        // --- detect (old index, both add and remove sides) ---
        let t = tick();
        let mut fallback: Option<String> = None;
        if !self.flags.clean() {
            fallback = Some("old_revision_not_clean".into());
        }
        let mut affected: Vec<u32> = Vec::new();
        if fallback.is_none() {
            let both: Vec<u32> = adds.iter().chain(removes.iter()).copied().collect();
            match self.affected_by(&both) {
                Ok(a) => affected = a,
                Err(e) => fallback = Some(e),
            }
        }
        // apply the mask
        for &a in adds {
            self.st.active[a as usize] = true;
        }
        for &r in removes {
            self.st.active[r as usize] = false;
        }
        for &s in decl_on {
            self.st.decl_active[s as usize] = true;
        }
        for &s in decl_off {
            self.st.decl_active[s as usize] = false;
        }
        if fallback.is_none() {
            // new S_∅: a change means the global core moved
            let mut ax = Vec::new();
            let mut sig = Vec::new();
            module(&self.st, &mut self.w, &[], &mut ax, &mut sig);
            sig.sort_unstable();
            if sig != self.s_empty {
                fallback = Some("empty_module_changed".into());
            }
            p.new_s_empty = sig;
            let gone: HashSet<u32> = gone_subjects.iter().copied().collect();
            affected.retain(|x| !gone.contains(x));
            affected.extend(new_subjects.iter().copied());
            affected.sort_unstable();
            affected.dedup();
        }
        ph.detect = t.lap().0;
        // --- extract: per-subject modules in the NEW revision (= index maintenance) ---
        let t = tick();
        let mut in_mod = vec![false; self.st.comps.len()];
        let mut mod_sig_mark = vec![false; self.st.names.len()];
        let mut mod_sig: Vec<u32> = Vec::new();
        if fallback.is_none() {
            let mut ax = Vec::new();
            for &x in &affected {
                ax.clear();
                let mut sig = Vec::new();
                if sabotage == Sabotage::ShallowReplaceAll {
                    for &(a, ti) in &self.st.by_primary[x as usize] {
                        if self.st.active[a as usize] && self.st.trig[a as usize][ti as usize] == [x]
                        {
                            ax.push(a);
                            sig.extend(self.st.sig[a as usize].iter().copied());
                        }
                    }
                    sig.push(x);
                } else {
                    module(&self.st, &mut self.w, &[x], &mut ax, &mut sig);
                }
                for &a in &ax {
                    if !in_mod[a as usize] {
                        in_mod[a as usize] = true;
                        p.module_ax.push(a);
                    }
                }
                for &s in &sig {
                    if !mod_sig_mark[s as usize] {
                        mod_sig_mark[s as usize] = true;
                        mod_sig.push(s);
                    }
                }
                sig.sort_unstable();
                sig.dedup();
                p.new_s.push(sig);
            }
            let n_act = self.st.n_active();
            if sabotage == Sabotage::None && p.module_ax.len() * 2 > n_act {
                fallback = Some(format!("module_too_large:{}of{}", p.module_ax.len(), n_act));
            }
        }
        ph.extract = t.lap().0;
        // --- prepare + classify + merge ---
        if fallback.is_none() {
            let t = tick();
            let mut o = onto_of(&self.st, p.module_ax.iter().copied(), Some(&mod_sig));
            for &x in &affected {
                // every affected subject must be reported by the module run
                o.insert(Component::DeclareClass(horned_owl::model::DeclareClass(
                    self.build.class(self.st.names[x as usize].as_str()),
                )));
            }
            ph.prepare = t.lap().0;
            let t = tick();
            let mc = run_classify(&o);
            ph.classify = t.lap().0;
            let t = tick();
            let mflags = Flags::of(&mc);
            if !mflags.clean() {
                fallback = Some(format!("module_run_not_clean:{mflags:?}"));
            } else {
                let mut is_aff = vec![false; self.st.names.len()];
                for &x in &affected {
                    is_aff[x as usize] = true;
                }
                let cls = mc.classes();
                p.module_classes = cls.len();
                let map: Vec<u32> = cls.iter().map(|s| self.st.syms[s.as_str()]).collect();
                let mut seen_aff = 0usize;
                for i in 0..cls.len() {
                    let y = map[i];
                    let row: Row = mc.exp777_row(i).map(|r| {
                        let mut v: Vec<u32> = r.iter().map(|&j| map[j as usize]).collect();
                        v.sort_unstable();
                        v
                    });
                    if is_aff[y as usize] {
                        seen_aff += 1;
                        // additions-only: rows may only grow (or the subject turn unsat)
                        if removes.is_empty() {
                            if let (Some(Some(old)), Some(new)) = (self.rows.get(&y), &row) {
                                if !old.iter().all(|s| new.binary_search(s).is_ok()) {
                                    p.guard_failures.push(format!("non_monotone:{y}"));
                                }
                            }
                            if let (Some(None), Some(_)) = (self.rows.get(&y), &row) {
                                p.guard_failures.push(format!("unsat_to_sat_on_add:{y}"));
                            }
                        }
                        p.new_rows.push((y, row));
                    } else if sabotage == Sabotage::ShallowReplaceAll {
                        p.new_rows.push((y, row));
                    } else if self.is_subject[y as usize] && !gone_subjects.contains(&y) {
                        // incidental row: must equal the retained one; never replaces it
                        if self.rows.get(&y) != Some(&row) {
                            p.guard_failures.push(format!("incidental_mismatch:{y}"));
                        }
                    }
                }
                if seen_aff != affected.len() {
                    p.guard_failures.push("seed_missing_from_module".into());
                }
                if !p.guard_failures.is_empty() && sabotage == Sabotage::None {
                    fallback = Some(format!("guard:{}", p.guard_failures[0]));
                }
            }
            ph.merge = t.lap().0;
            let stop = t_all.lap();
            drop(mc);
            drop(o);
            if fallback.is_none() {
                ph.total_cpu = stop.0;
                ph.total_wall = stop.1;
            }
        }
        if let Some(reason) = &fallback {
            p.new_rows.clear();
            if allow_fallback_fresh {
                let t = tick();
                let fc = run_classify(new_full);
                ph.fresh_fallback = t.lap().0;
                let stop = t_all.lap();
                ph.total_cpu = stop.0;
                ph.total_wall = stop.1;
                p.fresh = Some((canon(&fc, &self.st), Flags::of(&fc)));
            } else {
                let stop = t_all.lap();
                ph.total_cpu = stop.0;
                ph.total_wall = stop.1;
            }
            let _ = reason;
        }
        p.affected = affected;
        p.fallback = fallback;
        p.ph = ph;
        p
    }
    /// The merged result of a plan, as a fresh `Canon` (does not mutate).
    fn merged(&self, p: &Plan) -> (Canon, Flags) {
        if let Some((c, f)) = &p.fresh {
            return (c.clone(), f.clone());
        }
        let mut c = self.rows.clone();
        for g in &p.removed_subjects {
            c.remove(g);
        }
        for (y, r) in &p.new_rows {
            c.insert(*y, r.clone());
        }
        (c, self.flags.clone())
    }
    /// Commit a plan computed by `plan` (the store mask is already at the new revision).
    fn commit(&mut self, p: Plan) {
        if let Some((c, f)) = p.fresh {
            // full rebuild: re-index everything
            self.rows = c;
            self.flags = f;
            let canon = self.rows.clone();
            self.set_subjects(&canon);
            for v in &mut self.s_of {
                v.clear();
            }
            let subs = self.subjects.clone();
            self.index_subjects(&subs);
            self.index_empty();
            return;
        }
        for g in &p.removed_subjects {
            self.rows.remove(g);
            self.is_subject[*g as usize] = false;
            self.s_of[*g as usize].clear();
        }
        for (i, &x) in p.affected.iter().enumerate() {
            self.s_of[x as usize] = p.new_s[i].clone();
            self.is_subject[x as usize] = true;
        }
        for (y, r) in p.new_rows {
            self.rows.insert(y, r);
        }
        self.subjects = self.rows.keys().copied().collect();
        self.subjects.sort_unstable();
        self.s_empty = p.new_s_empty;
    }
}

// ---------- loading ----------
fn parse(path: &str) -> Onto {
    let src = std::fs::read_to_string(path).expect("read ontology");
    let mut reader = std::io::Cursor::new(src);
    let (onto, _): (Onto, _) =
        read_ofn(&mut reader, ParserConfiguration::default()).expect("parse ofn");
    onto
}
/// Add a parsed ontology's logical axioms and declarations to the store.
/// Returns (axiom ids, declared symbols).
fn ingest(st: &mut Store, onto: &Onto) -> (Vec<u32>, Vec<u32>) {
    let (fixed, logical) = logical_axioms(onto);
    let mut ids = Vec::with_capacity(logical.len());
    for c in logical {
        ids.push(st.add_axiom(c));
    }
    ids.sort_unstable();
    ids.dedup();
    let mut dsyms = Vec::new();
    for c in fixed {
        if let Some(e) = decl_entity(&c) {
            let s = st.sym(e);
            if !st.decls[s as usize].contains(&c) {
                st.decls[s as usize].push(c);
            }
            dsyms.push(s);
        }
    }
    dsyms.sort_unstable();
    dsyms.dedup();
    (ids, dsyms)
}
fn new_session(st: Store, base: &Classification) -> Session {
    let w = Work::new(&st);
    let rows = canon(base, &st);
    let mut s = Session {
        st,
        build: Build::new_rc(),
        w,
        subjects: Vec::new(),
        is_subject: Vec::new(),
        s_of: Vec::new(),
        s_empty: Vec::new(),
        rows: Canon::new(),
        flags: Flags::of(base),
    };
    s.set_subjects(&rows);
    s.rows = rows;
    s
}
fn quant(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() { f64::NAN } else { v[((v.len() - 1) as f64 * q).round() as usize] }
}
fn med(v: &[f64]) -> f64 {
    let mut w = v.to_vec();
    quant(&mut w, 0.5)
}

/// Cross-check the trigger-based extractor against `justify::extract_bot_module`.
fn crosscheck(sess: &mut Session, k: usize, rng: &mut Rng) -> (usize, usize, usize, usize) {
    let active: Vec<Comp> = (0..sess.st.comps.len())
        .filter(|&a| sess.st.active[a])
        .map(|a| sess.st.comps[a].clone())
        .collect();
    let xs = rng.sample(&sess.subjects, k);
    let (mut bad, mut mine_tot, mut theirs_tot) = (0, 0, 0);
    for &x in &xs {
        let mut ax = Vec::new();
        let mut sig = Vec::new();
        module(&sess.st, &mut sess.w, &[x], &mut ax, &mut sig);
        let mine: HashSet<u32> = ax.iter().copied().collect();
        let seed: HashSet<String> = std::iter::once(sess.st.names[x as usize].clone()).collect();
        let theirs = extract_bot_module(&active, &seed);
        mine_tot += mine.len();
        theirs_tot += theirs.len();
        for c in &theirs {
            if !mine.contains(&sess.st.ax_index[c]) {
                bad += 1;
            }
        }
    }
    (xs.len(), bad, mine_tot, theirs_tot)
}

// ---------- held-out experiment ----------
#[allow(clippy::too_many_lines)]
fn heldout(args: &[String]) {
    let path = &args[0];
    let tag = &args[1];
    let n_single: usize = args[2].parse().unwrap();
    let n_b10: usize = args[3].parse().unwrap();
    let n_b100: usize = args[4].parse().unwrap();
    let n_b1000: usize = args.get(5).map_or(0, |s| s.parse().unwrap());
    let reps: usize = args.get(6).map_or(5, |s| s.parse().unwrap());
    let t = tick();
    let onto = parse(path);
    let parse_cpu = t.lap().0;
    let mut st = Store::default();
    let (ids, dsyms) = ingest(&mut st, &onto);
    drop(onto);
    st.build_index();
    for &a in &ids {
        st.active[a as usize] = true;
    }
    for &s in &dsyms {
        st.decl_active[s as usize] = true;
    }
    let full = full_onto(&st);
    let t = tick();
    let base = run_classify(&full);
    let base_cpu = t.lap().0;
    let base_flags = Flags::of(&base);
    let base_canon = canon(&base, &st);
    let n_classes = base.classes().len();
    drop(base);
    let mut sess = new_session(st, &run_classify(&full));
    let t = tick();
    let subs = sess.subjects.clone();
    let idx_entries = sess.index_subjects(&subs);
    sess.index_empty();
    let index_cpu = t.lap().0;
    // per-axiom module-membership counts (for stratification)
    let mut cnt = vec![0u32; sess.st.comps.len()];
    {
        let mut ax = Vec::new();
        let mut sig = Vec::new();
        for &x in &subs {
            ax.clear();
            sig.clear();
            module(&sess.st, &mut sess.w, &[x], &mut ax, &mut sig);
            for &a in &ax {
                cnt[a as usize] += 1;
            }
        }
    }
    let mut rng = Rng(0x0777_0777_0777_0777);
    let (ck_n, ck_bad, ck_mine, ck_theirs) = crosscheck(&mut sess, 12, &mut rng);
    let n_ax = sess.st.comps.len();
    println!(
        "{{\"rec\":\"header\",\"tag\":\"{tag}\",\"classes\":{n_classes},\"axioms\":{n_ax},\"globals\":{},\"s_empty\":{},\"parse_cpu\":{parse_cpu:.3},\"base_fresh_cpu\":{base_cpu:.4},\"index_cpu\":{index_cpu:.4},\"index_entries\":{idx_entries},\"base_clean\":{},\"base_pairs\":{},\"crosscheck_seeds\":{ck_n},\"crosscheck_missing\":{ck_bad},\"crosscheck_mine\":{ck_mine},\"crosscheck_theirs\":{ck_theirs},\"flags\":\"{base_flags:?}\"}}",
        sess.st.globals.len(),
        sess.s_empty.len(),
        base_flags.clean(),
        pairs(&base_canon),
    );
    if !base_flags.clean() {
        println!("{{\"rec\":\"abort\",\"tag\":\"{tag}\",\"why\":\"base not clean\"}}");
        return;
    }
    // eligible held-out axioms: class axioms, non-global, every symbol still
    // present after removal (declared or used elsewhere), in some subject's module
    let eligible: Vec<u32> = (0..n_ax as u32)
        .filter(|&a| {
            let c = &sess.st.comps[a as usize];
            matches!(c, Component::SubClassOf(_) | Component::EquivalentClasses(_))
                && !sess.st.trig[a as usize].is_empty()
                && !sess.st.trig[a as usize].iter().any(Vec::is_empty)
                && sess.st.sig[a as usize].iter().all(|&s| {
                    sess.st.freq[s as usize] >= 2 || sess.st.decl_active[s as usize]
                })
        })
        .collect();
    let mut order = eligible.clone();
    order.sort_by_key(|&a| (cnt[a as usize], a));
    let n = order.len();
    let strata = [(0.0, 0.5), (0.5, 0.9), (0.9, 0.99), (0.99, 1.0)];
    let mut edits: Vec<(String, Vec<u32>)> = Vec::new();
    for (si, (lo, hi)) in strata.iter().enumerate() {
        let a = (n as f64 * lo) as usize;
        let b = ((n as f64 * hi) as usize).max(a + 1).min(n);
        let per = n_single / 4 + usize::from(si < n_single % 4);
        for ax in rng.sample(&order[a..b], per) {
            edits.push((format!("single_s{si}"), vec![ax]));
        }
    }
    for (k, nb) in [(10usize, n_b10), (100, n_b100), (1000, n_b1000)] {
        for _ in 0..nb {
            if eligible.len() >= k * 2 {
                edits.push((format!("batch{k}"), rng.sample(&eligible, k)));
            }
        }
    }
    println!(
        "{{\"rec\":\"plan\",\"tag\":\"{tag}\",\"eligible\":{},\"edits\":{}}}",
        eligible.len(),
        edits.len()
    );
    let mut fresh_canon_cache: Option<(Canon, Flags)> = None;
    for (ei, (label, delta)) in edits.iter().enumerate() {
        // ---- build the OLD revision (O − δ) and its session state ----
        // subjects whose module (in O) contains a δ axiom: their S changes in O − δ
        let touched = sess.affected_by(delta).unwrap_or_default();
        let saved: Vec<Vec<u32>> = touched.iter().map(|&x| sess.s_of[x as usize].clone()).collect();
        let saved_empty = sess.s_empty.clone();
        for &a in delta {
            sess.st.active[a as usize] = false;
        }
        sess.index_subjects(&touched);
        sess.index_empty();
        let old_onto = full_onto(&sess.st);
        let oc = run_classify(&old_onto);
        let old_flags = Flags::of(&oc);
        let old_canon = canon(&oc, &sess.st);
        drop(oc);
        drop(old_onto);
        let sig_changed = old_canon.len() != base_canon.len();
        sess.rows = old_canon;
        sess.flags = old_flags.clone();
        // ---- timed arms, interleaved ----
        let mut loc_cpu = Vec::new();
        let mut loc_wall = Vec::new();
        let mut fresh_cpu = Vec::new();
        let mut fresh_wall = Vec::new();
        let mut last_plan: Option<Plan> = None;
        let mut merged: Option<(Canon, Flags)> = None;
        for rep in 0..reps {
            let run_loc = |sess: &mut Session| {
                let p = sess.plan(delta, &[], &[], &[], &[], &[], &full, Sabotage::None, true);
                // restore the old mask for the next rep
                for &a in delta {
                    sess.st.active[a as usize] = false;
                }
                p
            };
            let run_fresh = |fc: &mut Option<(Canon, Flags)>, st: &Store| {
                let t = tick();
                let c = run_classify(&full);
                let (c_cpu, c_wall) = t.lap();
                if fc.is_none() {
                    *fc = Some((canon(&c, st), Flags::of(&c)));
                }
                drop(c);
                (c_cpu, c_wall)
            };
            let loc_first = rep % 2 == 0;
            if loc_first {
                let p = run_loc(&mut sess);
                loc_cpu.push(p.ph.total_cpu);
                loc_wall.push(p.ph.total_wall);
                if merged.is_none() {
                    merged = Some(sess.merged(&p));
                }
                last_plan = Some(p);
            }
            let (c, wl) = run_fresh(&mut fresh_canon_cache, &sess.st);
            fresh_cpu.push(c);
            fresh_wall.push(wl);
            if !loc_first {
                let p = run_loc(&mut sess);
                loc_cpu.push(p.ph.total_cpu);
                loc_wall.push(p.ph.total_wall);
                if merged.is_none() {
                    merged = Some(sess.merged(&p));
                }
                last_plan = Some(p);
            }
        }
        let p = last_plan.unwrap();
        let (mc, mf) = merged.unwrap();
        let (fc, ff) = fresh_canon_cache.as_ref().unwrap();
        // ---- comparison (untimed) ----
        let (ndiff, ex) = diff_count(&mc, fc);
        let rows_ok = ndiff == 0;
        let unsat_m: usize = mc.values().filter(|r| r.is_none()).count();
        let unsat_f: usize = fc.values().filter(|r| r.is_none()).count();
        let flags_ok = mf == *ff;
        let probe: Vec<u32> = p.affected.iter().copied().take(300).collect();
        let eq_ok = equiv_groups(&mc, &probe) == equiv_groups(fc, &probe);
        let direct_ok = probe.iter().take(100).all(|&x| direct_from_rows(&mc, x) == direct_from_rows(fc, x));
        let changed = diff_count(&sess.rows, fc).0;
        let old_only_equal = changed == 0;
        // negative control B (first 4 edits + every 10th): shallow module, replace-all
        let mut shallow_lost: i64 = -1;
        if ei < 4 || ei % 10 == 0 {
            let sp = sess.plan(delta, &[], &[], &[], &[], &[], &full, Sabotage::ShallowReplaceAll, false);
            for &a in delta {
                sess.st.active[a as usize] = false;
            }
            let (sc, _) = sess.merged(&sp);
            shallow_lost = lost_pairs(fc, &sc) as i64;
        }
        let ex_names: Vec<&str> = ex.iter().map(|&s| sess.st.names[s as usize].as_str()).collect();
        println!(
            "{{\"rec\":\"edit\",\"tag\":\"{tag}\",\"i\":{ei},\"label\":\"{label}\",\"delta\":{},\"kind\":\"{}\",\"affected\":{},\"module_ax\":{},\"module_classes\":{},\"fallback\":{},\"loc_cpu\":{:.6},\"loc_cpu_min\":{:.6},\"loc_wall\":{:.6},\"fresh_cpu\":{:.6},\"fresh_wall\":{:.6},\"detect\":{:.6},\"extract\":{:.6},\"prepare\":{:.6},\"classify\":{:.6},\"merge\":{:.6},\"rows_ok\":{rows_ok},\"diff_subjects\":{ndiff},\"unsat_merged\":{unsat_m},\"unsat_fresh\":{unsat_f},\"flags_ok\":{flags_ok},\"equiv_ok\":{eq_ok},\"direct_ok\":{direct_ok},\"changed_subjects\":{changed},\"old_only_equal\":{old_only_equal},\"shallow_lost\":{shallow_lost},\"sig_changed\":{sig_changed},\"old_clean\":{},\"guards\":{},\"diff_examples\":{:?}}}",
            delta.len(),
            kind(&sess.st.comps[delta[0] as usize]),
            p.affected.len(),
            p.module_ax.len(),
            p.module_classes,
            p.fallback.as_ref().map_or("null".to_string(), |s| format!("\"{s}\"")),
            med(&loc_cpu),
            loc_cpu.iter().copied().fold(f64::INFINITY, f64::min),
            med(&loc_wall),
            med(&fresh_cpu),
            med(&fresh_wall),
            p.ph.detect,
            p.ph.extract,
            p.ph.prepare,
            p.ph.classify,
            p.ph.merge,
            old_flags.clean(),
            p.guard_failures.len(),
            ex_names,
        );
        // ---- restore the base (O) state ----
        for &a in delta {
            sess.st.active[a as usize] = true;
        }
        for (i, &x) in touched.iter().enumerate() {
            sess.s_of[x as usize] = saved[i].clone();
        }
        sess.s_empty = saved_empty;
    }
    println!("{{\"rec\":\"done\",\"tag\":\"{tag}\",\"peak_rss_kb\":{}}}", peak_rss_kb());
}

// ---------- real release-to-release update ----------
#[allow(clippy::too_many_lines)]
fn release(args: &[String]) {
    let (old_p, new_p, tag) = (&args[0], &args[1], &args[2]);
    let reps: usize = args.get(3).map_or(5, |s| s.parse().unwrap());
    let oo = parse(old_p);
    let no = parse(new_p);
    let mut st = Store::default();
    let (old_ids, old_decl) = ingest(&mut st, &oo);
    let (new_ids, new_decl) = ingest(&mut st, &no);
    drop(oo);
    drop(no);
    st.build_index();
    let olds: HashSet<u32> = old_ids.iter().copied().collect();
    let news: HashSet<u32> = new_ids.iter().copied().collect();
    let mut adds: Vec<u32> = new_ids.iter().copied().filter(|a| !olds.contains(a)).collect();
    let mut removes: Vec<u32> = old_ids.iter().copied().filter(|a| !news.contains(a)).collect();
    adds.sort_unstable();
    removes.sort_unstable();
    let od: HashSet<u32> = old_decl.iter().copied().collect();
    let nd: HashSet<u32> = new_decl.iter().copied().collect();
    let decl_on: Vec<u32> = new_decl.iter().copied().filter(|s| !od.contains(s)).collect();
    let decl_off: Vec<u32> = old_decl.iter().copied().filter(|s| !nd.contains(s)).collect();
    // new full revision (for the fresh arm and the reference)
    for &a in &new_ids {
        st.active[a as usize] = true;
    }
    for &s in &new_decl {
        st.decl_active[s as usize] = true;
    }
    let new_full = full_onto(&st);
    let nc = run_classify(&new_full);
    let new_canon = canon(&nc, &st);
    let new_flags = Flags::of(&nc);
    drop(nc);
    // old revision
    for a in &mut st.active {
        *a = false;
    }
    for d in &mut st.decl_active {
        *d = false;
    }
    for &a in &old_ids {
        st.active[a as usize] = true;
    }
    for &s in &old_decl {
        st.decl_active[s as usize] = true;
    }
    let old_full = full_onto(&st);
    let t = tick();
    let oc = run_classify(&old_full);
    let old_fresh_cpu = t.lap().0;
    let mut sess = new_session(st, &oc);
    drop(oc);
    drop(old_full);
    let t = tick();
    let subs = sess.subjects.clone();
    let idx_entries = sess.index_subjects(&subs);
    sess.index_empty();
    let index_cpu = t.lap().0;
    let old_canon = sess.rows.clone();
    let new_subjects: Vec<u32> =
        new_canon.keys().copied().filter(|k| !old_canon.contains_key(k)).collect();
    let gone_subjects: Vec<u32> =
        old_canon.keys().copied().filter(|k| !new_canon.contains_key(k)).collect();
    let mut kinds: HashMap<&'static str, (usize, usize)> = HashMap::new();
    for &a in &adds {
        kinds.entry(kind(&sess.st.comps[a as usize])).or_default().0 += 1;
    }
    for &a in &removes {
        kinds.entry(kind(&sess.st.comps[a as usize])).or_default().1 += 1;
    }
    println!(
        "{{\"rec\":\"release_header\",\"tag\":\"{tag}\",\"old_axioms\":{},\"new_axioms\":{},\"adds\":{},\"removes\":{},\"old_classes\":{},\"new_classes\":{},\"new_subjects\":{},\"gone_subjects\":{},\"decl_on\":{},\"decl_off\":{},\"old_fresh_cpu\":{old_fresh_cpu:.4},\"index_cpu\":{index_cpu:.4},\"index_entries\":{idx_entries},\"old_clean\":{},\"new_clean\":{},\"kinds_add_remove\":\"{kinds:?}\"}}",
        old_ids.len(),
        new_ids.len(),
        adds.len(),
        removes.len(),
        old_canon.len(),
        new_canon.len(),
        new_subjects.len(),
        gone_subjects.len(),
        decl_on.len(),
        decl_off.len(),
        sess.flags.clean(),
        new_flags.clean(),
    );
    let mut loc_cpu = Vec::new();
    let mut loc_wall = Vec::new();
    let mut fresh_cpu = Vec::new();
    let mut fresh_wall = Vec::new();
    let mut last: Option<Plan> = None;
    for rep in 0..reps {
        let mut run_loc = |sess: &mut Session| {
            let p = sess.plan(
                &adds, &removes, &new_subjects, &gone_subjects, &decl_on, &decl_off, &new_full,
                Sabotage::None, true,
            );
            loc_cpu.push(p.ph.total_cpu);
            loc_wall.push(p.ph.total_wall);
            // revert the mask
            for &a in &adds {
                sess.st.active[a as usize] = false;
            }
            for &r in &removes {
                sess.st.active[r as usize] = true;
            }
            for &s in &decl_on {
                sess.st.decl_active[s as usize] = false;
            }
            for &s in &decl_off {
                sess.st.decl_active[s as usize] = true;
            }
            p
        };
        if rep % 2 == 0 {
            last = Some(run_loc(&mut sess));
        }
        let t = tick();
        let c = run_classify(&new_full);
        let l = t.lap();
        fresh_cpu.push(l.0);
        fresh_wall.push(l.1);
        drop(c);
        if rep % 2 == 1 {
            last = Some(run_loc(&mut sess));
        }
    }
    let p = last.unwrap();
    let (mc, mf) = sess.merged(&p);
    let (ndiff, ex) = diff_count(&mc, &new_canon);
    let changed = diff_count(&old_canon, &new_canon).0;
    let probe: Vec<u32> = p.affected.iter().copied().take(500).collect();
    let eq_ok = equiv_groups(&mc, &probe) == equiv_groups(&new_canon, &probe);
    let ex_names: Vec<&str> = ex.iter().map(|&s| sess.st.names[s as usize].as_str()).collect();
    let reused = new_canon.len().saturating_sub(p.affected.len());
    println!(
        "{{\"rec\":\"release\",\"tag\":\"{tag}\",\"affected\":{},\"reused_rows\":{},\"module_ax\":{},\"module_classes\":{},\"fallback\":{},\"loc_cpu\":{:.6},\"loc_wall\":{:.6},\"fresh_cpu\":{:.6},\"fresh_wall\":{:.6},\"detect\":{:.6},\"extract\":{:.6},\"prepare\":{:.6},\"classify\":{:.6},\"merge\":{:.6},\"fresh_fallback\":{:.6},\"rows_ok\":{},\"diff_subjects\":{ndiff},\"flags_ok\":{},\"equiv_ok\":{eq_ok},\"changed_subjects\":{changed},\"unsat_merged\":{},\"unsat_fresh\":{},\"guards\":{:?},\"diff_examples\":{:?},\"loc_cpu_all\":{:?},\"fresh_cpu_all\":{:?},\"peak_rss_kb\":{}}}",
        p.affected.len(),
        if p.fallback.is_some() { 0 } else { reused },
        p.module_ax.len(),
        p.module_classes,
        p.fallback.as_ref().map_or("null".to_string(), |s| format!("\"{s}\"")),
        med(&loc_cpu),
        med(&loc_wall),
        med(&fresh_cpu),
        med(&fresh_wall),
        p.ph.detect,
        p.ph.extract,
        p.ph.prepare,
        p.ph.classify,
        p.ph.merge,
        p.ph.fresh_fallback,
        ndiff == 0,
        mf == new_flags,
        mc.values().filter(|r| r.is_none()).count(),
        new_canon.values().filter(|r| r.is_none()).count(),
        p.guard_failures.iter().take(5).collect::<Vec<_>>(),
        ex_names,
        loc_cpu,
        fresh_cpu,
        peak_rss_kb(),
    );
}

// ---------- selftest: instrument controls ----------
fn selftest() {
    let src = r"Prefix(:=<http://x/>)
Ontology(<http://x/o>
Declaration(Class(:X)) Declaration(Class(:Y)) Declaration(Class(:Z)) Declaration(Class(:W)) Declaration(Class(:V)) Declaration(Class(:U))
Declaration(Class(:P)) Declaration(Class(:Q)) Declaration(ObjectProperty(:r))
SubClassOf(:X :Y)
SubClassOf(:Y :Z)
SubClassOf(:W :Y)
SubClassOf(:V :U)
SubClassOf(:X :V)
EquivalentClasses(:P ObjectIntersectionOf(:Z ObjectSomeValuesFrom(:r :U)))
SubClassOf(:Q ObjectSomeValuesFrom(:r :V))
SubClassOf(:Q :W)
)";
    let mut reader = std::io::Cursor::new(src.to_string());
    let (onto, _): (Onto, _) = read_ofn(&mut reader, ParserConfiguration::default()).unwrap();
    let mut st = Store::default();
    let (ids, dsyms) = ingest(&mut st, &onto);
    st.build_index();
    for &a in &ids {
        st.active[a as usize] = true;
    }
    for &s in &dsyms {
        st.decl_active[s as usize] = true;
    }
    let full = full_onto(&st);
    let fresh = run_classify(&full);
    let fc = canon(&fresh, &st);
    // held-out edit: X ⊑ V
    let x = st.syms["http://x/X"];
    let v = st.syms["http://x/V"];
    let delta: Vec<u32> = (0..st.comps.len() as u32)
        .filter(|&a| matches!(&st.comps[a as usize], Component::SubClassOf(_)) && st.sig[a as usize] == { let mut s = vec![x, v]; s.sort_unstable(); s })
        .collect();
    assert_eq!(delta.len(), 1);
    st.active[delta[0] as usize] = false;
    let old = run_classify(&full_onto(&st));
    let mut sess = new_session(st, &old);
    let subs = sess.subjects.clone();
    sess.index_subjects(&subs);
    sess.index_empty();
    let mut ok = true;
    // 1. normal update equals fresh
    let p = sess.plan(&delta, &[], &[], &[], &[], &[], &full, Sabotage::None, false);
    sess.st.active[delta[0] as usize] = false;
    let (m, _) = sess.merged(&p);
    let d = diff_count(&m, &fc).0;
    println!("selftest normal: affected={} module_ax={} fallback={:?} diff={d} (want 0)", p.affected.len(), p.module_ax.len(), p.fallback);
    ok &= d == 0 && p.fallback.is_none();
    // 2. control A: old rows only must mismatch
    let d = diff_count(&sess.rows, &fc).0;
    println!("selftest control A (old rows only): diff={d} (want >0)");
    ok &= d > 0;
    // 3. control B: shallow module + replace-all must lose pairs
    let p = sess.plan(&delta, &[], &[], &[], &[], &[], &full, Sabotage::ShallowReplaceAll, false);
    sess.st.active[delta[0] as usize] = false;
    let (m, _) = sess.merged(&p);
    let lost = lost_pairs(&fc, &m);
    println!("selftest control B (shallow module, replace-all): lost_pairs={lost} (want >0)");
    ok &= lost > 0;
    // 4. the seeds-only merge on the SAME shallow module keeps incidental rows intact
    //    (Y keeps Y ⊑ Z): the guard reports the partial incidental row instead.
    println!("selftest control B guard failures recorded: {:?}", p.guard_failures);
    // 5. removal: remove X ⊑ V again from the new revision, expect the old rows
    sess.st.active[delta[0] as usize] = true;
    let subs = sess.subjects.clone();
    sess.index_subjects(&subs);
    sess.index_empty();
    let old_rows = sess.rows.clone();
    sess.rows = fc.clone();
    let mut st_old = full_onto(&sess.st);
    let _ = &mut st_old;
    let p = {
        // old revision as a SetOntology for fallback only
        sess.st.active[delta[0] as usize] = false;
        let o = full_onto(&sess.st);
        sess.st.active[delta[0] as usize] = true;
        sess.plan(&[], &delta, &[], &[], &[], &[], &o, Sabotage::None, false)
    };
    let (m, _) = sess.merged(&p);
    let d = diff_count(&m, &old_rows).0;
    println!("selftest removal: affected={} fallback={:?} diff={d} (want 0)", p.affected.len(), p.fallback);
    ok &= d == 0 && p.fallback.is_none();
    // 6. cross-check against justify::extract_bot_module
    let mut rng = Rng(7);
    let (n, bad, mine, theirs) = crosscheck(&mut sess, 8, &mut rng);
    println!("selftest crosscheck: seeds={n} missing={bad} mine={mine} theirs={theirs} (want missing=0)");
    ok &= bad == 0;
    println!("SELFTEST {}", if ok { "PASS" } else { "FAIL" });
    if !ok {
        std::process::exit(1);
    }
}

fn census(args: &[String]) {
    let onto = parse(&args[0]);
    let mut st = Store::default();
    let (ids, dsyms) = ingest(&mut st, &onto);
    st.build_index();
    for &a in &ids {
        st.active[a as usize] = true;
    }
    for &s in &dsyms {
        st.decl_active[s as usize] = true;
    }
    let full = full_onto(&st);
    let t = tick();
    let base = run_classify(&full);
    let c = t.lap().0;
    let f = Flags::of(&base);
    let mut kinds: HashMap<&'static str, usize> = HashMap::new();
    for cmp in &st.comps {
        *kinds.entry(kind(cmp)).or_default() += 1;
    }
    println!("classes={} axioms={} globals={} fresh_cpu={c:.3} clean={} flags={f:?} kinds={kinds:?}", base.classes().len(), st.comps.len(), st.globals.len(), f.clean());
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("selftest") => selftest(),
        Some("heldout") => heldout(&args[1..]),
        Some("release") => release(&args[1..]),
        Some("census") => census(&args[1..]),
        _ => eprintln!("usage: loc777 selftest | census <f> | heldout <f> <tag> <n> <b10> <b100> [b1000] [reps] | release <old> <new> <tag> [reps]"),
    }
}
