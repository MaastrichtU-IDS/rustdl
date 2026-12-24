//! #671 PR 1: the `RBox` analysis behind the automaton encoding of `∀` over non-simple roles
//! (Horrocks, Kutz and Sattler 2006, §4, as `HermiT` does it). Report only: nothing here changes
//! what any engine does. PR 2 rewrites the `TBox` with these automata.
//!
//! The analysis, in order:
//!
//! 1. **Role components.** The signed role graph (`r` and `r⁻` are separate nodes) gets an edge
//!    for every inclusion, both ways for `EquivalentObjectProperties`, `InverseObjectProperties`
//!    and `SymmetricObjectProperty`, each mirrored on the inverses. Its strongly connected
//!    components are the roles every later step works on, so equivalent roles, inverse pairs and
//!    symmetric roles never form false cycles (`InverseObjectProperties(part_of, has_part)` with
//!    both transitive).
//! 2. **Source chains.** Conversion folds a chain longer than 2 into length-2 legs over fresh
//!    `urn:rustdl-aux-role:` roles. Read as written, `R∘s₁∘s₂ ⊑ R` becomes a cycle through the
//!    auxiliary role; the analysis rebuilds each source chain from its legs instead. If that
//!    fails (an auxiliary role without exactly one producer and one consumer, or mentioned
//!    anywhere else), nothing is encoded: [`Fallback::AuxChain`].
//! 3. **Non-simple set.** Components with a transitivity axiom or a chain (length ≥ 2) on the
//!    right, closed upward and under inverse.
//! 4. **Regularity.** Every chain `S₁…Sₙ ⊑ R` is `R∘R ⊑ R`, `R∘S₂…Sₙ`, `S₁…Sₙ₋₁∘R`, or has every
//!    letter below `R`; with the inclusions of non-simple roles (`S ⊑ R` puts `S` below `R`) this
//!    gives a graph on inverse pairs of components that must be acyclic. A cycle is
//!    [`Fallback::NonRegular`]. This is the HKS condition on components. It is looser than
//!    OWL 2's literal order (and `HermiT`) on component-collapsed shapes such as transitivity
//!    written through an inverse (`Inverse(r, s)`, `s⁻∘s⁻ ⊑ r`): those are accepted here, and
//!    the automata stay exact on them, but `HermiT` rejects them, so it cannot adjudicate them.
//! 5. **Automata.** `B_R` for every non-simple component, built from `i_R -R-> f_R`, an `ε` back
//!    edge for transitivity, a fresh path per chain (a loop at `f_R` or `i_R` for the left- or
//!    right-recursive forms), and `i_R -S-> f_R` per sub-role. Every transition over another
//!    non-simple role is then replaced by a **copy** of that role's automaton (never shared states:
//!    sharing can accept a cross word, the false-unsat direction). `B_{R⁻}` is `B_R` reversed with
//!    inverted letters. A letter is read through the role hierarchy, as `apply_forall` reads `∀s`
//!    (`edge_satisfies`), so simple sub-roles need no transition of their own.
//! 6. **Reflexive legs.** A role is *nullable* when it is reflexive, has a nullable sub-role, or is
//!    the right side of a chain of nullable roles. A transition over a nullable letter gets a
//!    parallel `ε`, so `r∘s ⊑ t` with `Reflexive(s)` gives `r` a word of `t`.
//! 7. **Caps and profile.** More than [`max_role_states`] states for one role or
//!    [`max_total_states`] across retained components (both signs of an inverse pair counted, since the encoding can use
//!    both) is [`Fallback::StateCap`]. A non-simple role in a cardinality
//!    restriction other than `≥ 1` (functional and inverse functional included), in
//!    `ObjectHasSelf`, `DisjointObjectProperties`, asymmetry or irreflexivity is
//!    [`Fallback::OutOfProfile`] (OWL 2 DL's global restrictions; the encoding has no rule for
//!    them).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

use crate::ir::{ConceptExpr, ConceptId, Role, RoleId};
use crate::ontology::{Axiom, InternalOntology, SubRolePath};

mod encode;
pub use encode::{
    EncodeStats, Encoded, FRESH_PREFIX, Fresh, Marker, ProbeFamily, drop_chain_axioms, encode,
    encode_ref, encode_with, negative_assertion_filler,
};

/// The IRI prefix of the auxiliary roles `decompose_long_chains` introduces.
pub const AUX_ROLE_PREFIX: &str = "urn:rustdl-aux-role:";

/// A component or state index as the `u32` the automata store. Both come from `u32`-sized
/// tables (role ids and the state caps), so this never fails in practice.
fn id(x: usize) -> u32 {
    u32::try_from(x).expect("component and state indices fit in u32")
}

/// `RUSTDL_NONSIMPLE_REPORT=1` (default off, report only): print [`NonSimpleReport`] to stderr
/// once per prepared ontology. Output is otherwise byte-identical.
#[must_use]
pub fn report_enabled() -> bool {
    std::env::var_os("RUSTDL_NONSIMPLE_REPORT").is_some_and(|v| v == "1")
}

/// Per-role state cap: `RUSTDL_NONSIMPLE_MAX_ROLE_STATES`, default 128 (#671 PR 3, measured
/// on the files 64 capped: same answers; classify CPU with the wedge reading it, median 1.33×
/// and 0.77–1.93× over 17 files that finish).
#[must_use]
pub fn max_role_states() -> usize {
    env_usize("RUSTDL_NONSIMPLE_MAX_ROLE_STATES", 128)
}

/// Total state cap over retained non-simple components, counting both signs of an inverse pair:
/// `RUSTDL_NONSIMPLE_MAX_STATES`, default 4,096.
#[must_use]
pub fn max_total_states() -> usize {
    env_usize("RUSTDL_NONSIMPLE_MAX_STATES", 4096)
}

/// Cap on the axioms the encoding adds (Fable's review of #679, F2):
/// `RUSTDL_NONSIMPLE_MAX_AXIOMS`, default 250,000. The state caps bound each automaton, but the
/// output is states × fillers; past this the ontology falls back with
/// [`Fallback::OutputCap`].
#[must_use]
pub fn max_added_axioms() -> usize {
    env_usize("RUSTDL_NONSIMPLE_MAX_AXIOMS", 250_000)
}

/// `RUSTDL_NONSIMPLE_ENCODE` (**default on** since #671 PR 5; `=0` turns it off): when the
/// encoding applies, the wedge reads it without chain or transitivity clauses (PR 3), and the
/// tableau's prepared `TBox` is the encoding, with chain edges materialised only between nominal
/// nodes (PR 4).
#[must_use]
pub fn encode_enabled() -> bool {
    std::env::var_os("RUSTDL_NONSIMPLE_ENCODE").is_none_or(|v| v != "0")
}

/// `RUSTDL_NONSIMPLE_REGIME` (**default on** since #674; `=0` turns it off; #671 PR 4): with the
/// encoding applied, the tableau's blocking regime (#664) admits an ontology with role chains or
/// transitive roles. Without `RUSTDL_NONSIMPLE_ENCODE` it does nothing.
#[must_use]
pub fn regime_enabled() -> bool {
    std::env::var_os("RUSTDL_NONSIMPLE_REGIME").is_none_or(|v| v != "0")
}

/// `RUSTDL_NONSIMPLE_STATE_CAP_RETRY` (**default on**; `=0` turns it off; #674): inside
/// [`per_query_scope`], retry a `state_cap` fallback with minimised automata. Off, no surface
/// retries: `prove`, `instance`, `instances` and `instances-expr` answer as before #791, and
/// `sat`, `subclass` and the other scoped surfaces as before #719. The switch for a deployment
/// that cannot afford the retry's cost (on `ore_ont_1066`, peak RSS 0.47 → 1.38 GB).
#[must_use]
pub fn state_cap_retry_enabled() -> bool {
    std::env::var_os("RUSTDL_NONSIMPLE_STATE_CAP_RETRY").is_none_or(|v| v != "0")
}

/// #674 (Codex's review of #791): the bound on the states of the automata the minimised retry
/// builds for components the encoding never reads. They are not rewritten, so they do not count
/// toward `total_cap`, but they are held in memory; past this the retry fails as `state_cap`.
#[must_use]
pub(crate) fn unread_state_cap(total_cap: usize) -> usize {
    total_cap.saturating_mul(64)
}

fn env_usize(key: &str, default: usize) -> usize {
    std::env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

/// Why an ontology is not encoded (all or nothing per ontology).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Fallback {
    /// A chain cannot be read back from conversion's auxiliary roles: an auxiliary role
    /// without exactly one producing and one consuming chain, or mentioned anywhere else (a
    /// user IRI in the `urn:rustdl-aux-role:` namespace, a sub-ontology missing a leg). The
    /// automata would miss words, so nothing is encoded.
    AuxChain,
    /// The role hierarchy is not regular on components.
    NonRegular,
    /// A non-simple role is used where the encoding has no rule.
    OutOfProfile,
    /// An automaton exceeds a state cap.
    StateCap,
    /// The encoding would add more than [`max_added_axioms`] axioms (F2). Known only after
    /// encoding, so the analysis never reports it; [`Marker`] does.
    OutputCap,
}

impl Fallback {
    /// The name used in the report line and, later, in `nonsimple_unencoded`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuxChain => "aux_chain",
            Self::NonRegular => "non_regular",
            Self::OutOfProfile => "out_of_profile",
            Self::StateCap => "state_cap",
            Self::OutputCap => "output_cap",
        }
    }
}

/// A role component, signed: the inverse of a component is a component too.
pub type Comp = u32;

fn signed(r: Role) -> usize {
    match r {
        Role::Named(id) => 2 * id.index() as usize,
        Role::Inverse(id) => 2 * id.index() as usize + 1,
    }
}

/// The strongly connected components of the signed role graph.
#[derive(Clone, Debug)]
pub struct RoleComponents {
    comp_of: Vec<Comp>,
    inv: Vec<Comp>,
}

impl RoleComponents {
    /// The component of `r`.
    #[must_use]
    pub fn of(&self, r: Role) -> Comp {
        self.comp_of[signed(r)]
    }

    /// The component of the inverses of `c`'s members (`c` itself when `c` is symmetric).
    #[must_use]
    pub fn inverse(&self, c: Comp) -> Comp {
        self.inv[c as usize]
    }

    /// The number of components (signed).
    #[must_use]
    pub fn len(&self) -> usize {
        self.inv.len()
    }

    /// Whether there are no roles.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.inv.is_empty()
    }

    /// Components over `n` signed nodes with inclusion edges `edges` (`a ⊑ b`), already mirrored.
    fn build(n: usize, edges: &[(usize, usize)]) -> Self {
        // Kosaraju, iterative.
        let mut out = vec![Vec::new(); n];
        let mut inn = vec![Vec::new(); n];
        for &(a, b) in edges {
            out[a].push(b);
            inn[b].push(a);
        }
        let mut order = Vec::with_capacity(n);
        let mut seen = vec![false; n];
        for s in 0..n {
            if seen[s] {
                continue;
            }
            seen[s] = true;
            let mut stack = vec![(s, 0usize)];
            while let Some(&mut (v, ref mut i)) = stack.last_mut() {
                if *i < out[v].len() {
                    let w = out[v][*i];
                    *i += 1;
                    if !seen[w] {
                        seen[w] = true;
                        stack.push((w, 0));
                    }
                } else {
                    order.push(v);
                    stack.pop();
                }
            }
        }
        let mut comp_of = vec![u32::MAX; n];
        let mut num = 0u32;
        for &s in order.iter().rev() {
            if comp_of[s] != u32::MAX {
                continue;
            }
            comp_of[s] = num;
            let mut stack = vec![s];
            while let Some(v) = stack.pop() {
                for &w in &inn[v] {
                    if comp_of[w] == u32::MAX {
                        comp_of[w] = num;
                        stack.push(w);
                    }
                }
            }
            num += 1;
        }
        let mut inv = vec![0; num as usize];
        for (s, &c) in comp_of.iter().enumerate() {
            inv[c as usize] = comp_of[s ^ 1];
        }
        Self { comp_of, inv }
    }
}

/// An `ε`-free automaton over component letters. A transition letter `a` reads an edge of
/// component `b` when `b ⊑* a` ([`RBoxAnalysis::sub_comp`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Nfa {
    /// Number of states, all reachable from `initial` and co-reachable to a final state.
    pub num_states: u32,
    /// The initial state.
    pub initial: u32,
    /// Final states.
    pub finals: Vec<bool>,
    /// `(from, letter, to)`.
    pub transitions: Vec<(u32, Comp, u32)>,
}

impl Nfa {
    /// Whether the automaton accepts `word`, reading letters with `reads(transition, input)`.
    pub fn accepts(&self, word: &[Comp], reads: impl Fn(Comp, Comp) -> bool) -> bool {
        let n = self.num_states as usize;
        let mut cur = vec![false; n];
        cur[self.initial as usize] = true;
        for &b in word {
            let mut next = vec![false; n];
            for &(p, a, q) in &self.transitions {
                if cur[p as usize] && reads(a, b) {
                    next[q as usize] = true;
                }
            }
            cur = next;
        }
        cur.iter().zip(&self.finals).any(|(&c, &f)| c && f)
    }
}

impl Nfa {
    /// The minimal trimmed DFA over the same transition letters (#674): the subset construction
    /// from `initial`, Moore refinement, then states neither reachable nor co-reachable dropped.
    /// It accepts exactly the words `self` accepts (letters are compared as letters; the
    /// role-hierarchy reading happens at match time, after this). `None` when the subset
    /// construction passes `cap` states; the caller keeps `self` then.
    fn minimised(&self, cap: usize) -> Option<Self> {
        let n = self.num_states as usize;
        let mut out: Vec<Vec<(Comp, u32)>> = vec![Vec::new(); n];
        for &(p, a, q) in &self.transitions {
            out[p as usize].push((a, q));
        }
        // Subset construction. Subsets are sorted, so equal subsets compare equal.
        let mut ids: HashMap<Vec<u32>, u32> = HashMap::new();
        let mut sets: Vec<Vec<u32>> = vec![vec![self.initial]];
        ids.insert(sets[0].clone(), 0);
        let mut delta: Vec<BTreeMap<Comp, u32>> = vec![BTreeMap::new()];
        let mut i = 0;
        while i < sets.len() {
            let mut by: BTreeMap<Comp, Vec<u32>> = BTreeMap::new();
            for &p in &sets[i] {
                for &(a, q) in &out[p as usize] {
                    by.entry(a).or_default().push(q);
                }
            }
            for (a, mut t) in by {
                t.sort_unstable();
                t.dedup();
                let j = if let Some(&j) = ids.get(&t) {
                    j
                } else {
                    if sets.len() >= cap {
                        return None;
                    }
                    let j = id(sets.len());
                    ids.insert(t.clone(), j);
                    sets.push(t);
                    delta.push(BTreeMap::new());
                    j
                };
                delta[i].insert(a, j);
            }
            i += 1;
        }
        let d = sets.len();
        let fin: Vec<bool> = sets
            .iter()
            .map(|st| st.iter().any(|&q| self.finals[q as usize]))
            .collect();
        // Moore refinement on the partial DFA (a missing letter goes to an implicit dead
        // state, which every class agrees on). Refinement only splits classes, so it ends
        // when the class count stops growing.
        let mut class: Vec<u32> = fin.iter().map(|&f| u32::from(f)).collect();
        let mut count = class.iter().copied().collect::<HashSet<u32>>().len();
        loop {
            let mut sig: HashMap<(u32, Vec<(Comp, u32)>), u32> = HashMap::new();
            let mut next = vec![0u32; d];
            for st in 0..d {
                let key = (
                    class[st],
                    delta[st]
                        .iter()
                        .map(|(&a, &t)| (a, class[t as usize]))
                        .collect::<Vec<_>>(),
                );
                let k = id(sig.len());
                next[st] = *sig.entry(key).or_insert(k);
            }
            class = next;
            if sig.len() == count {
                break;
            }
            count = sig.len();
        }
        let m = count;
        let mut mfin = vec![false; m];
        let mut mtr: Vec<(u32, Comp, u32)> = Vec::new();
        for st in 0..d {
            mfin[class[st] as usize] |= fin[st];
            for (&a, &t) in &delta[st] {
                mtr.push((class[st], a, class[t as usize]));
            }
        }
        mtr.sort_unstable();
        mtr.dedup();
        Some(trim(class[0], &mfin, mtr))
    }
}

/// The automaton on states `0..finals.len()` with these transitions, cut down to the states
/// reachable from `initial` and co-reachable to a final state (`initial` always kept), and
/// renumbered in index order.
fn trim(initial: u32, finals: &[bool], transitions: Vec<(u32, Comp, u32)>) -> Nfa {
    let n = finals.len();
    let mut out = vec![Vec::new(); n];
    let mut inn = vec![Vec::new(); n];
    for &(a, _, b) in &transitions {
        out[a as usize].push(b as usize);
        inn[b as usize].push(a as usize);
    }
    let mut fwd = vec![false; n];
    fwd[initial as usize] = true;
    let mut stack = vec![initial as usize];
    while let Some(v) = stack.pop() {
        for &w in &out[v] {
            if !fwd[w] {
                fwd[w] = true;
                stack.push(w);
            }
        }
    }
    let mut bwd = finals.to_vec();
    let mut stack: Vec<usize> = (0..n).filter(|&st| finals[st]).collect();
    while let Some(v) = stack.pop() {
        for &w in &inn[v] {
            if !bwd[w] {
                bwd[w] = true;
                stack.push(w);
            }
        }
    }
    let keep = |st: usize| st == initial as usize || (fwd[st] && bwd[st]);
    let mut map = vec![u32::MAX; n];
    let mut k = 0u32;
    for (st, slot) in map.iter_mut().enumerate() {
        if keep(st) {
            *slot = k;
            k += 1;
        }
    }
    let mut kept: Vec<(u32, Comp, u32)> = transitions
        .into_iter()
        .filter(|&(a, _, b)| keep(a as usize) && keep(b as usize))
        .map(|(a, l, b)| (map[a as usize], l, map[b as usize]))
        .collect();
    kept.sort_unstable();
    Nfa {
        num_states: k,
        initial: map[initial as usize],
        finals: (0..n).filter(|&st| keep(st)).map(|st| finals[st]).collect(),
        transitions: kept,
    }
}

/// Whether `a` and `b` accept the same words over their transition letters (letters compared
/// as letters): a subset construction on the pair. Test-only (#674).
#[cfg(test)]
pub(crate) fn same_language(a: &Nfa, b: &Nfa) -> bool {
    fn index(x: &Nfa) -> HashMap<(u32, Comp), Vec<u32>> {
        let mut m: HashMap<(u32, Comp), Vec<u32>> = HashMap::new();
        for &(p, l, q) in &x.transitions {
            m.entry((p, l)).or_default().push(q);
        }
        m
    }
    fn step(m: &HashMap<(u32, Comp), Vec<u32>>, set: &[u32], l: Comp) -> Vec<u32> {
        let mut v: Vec<u32> = set
            .iter()
            .filter_map(|&p| m.get(&(p, l)))
            .flatten()
            .copied()
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
    let (ia, ib) = (index(a), index(b));
    let mut letters: Vec<Comp> = a
        .transitions
        .iter()
        .chain(&b.transitions)
        .map(|t| t.1)
        .collect();
    letters.sort_unstable();
    letters.dedup();
    let mut seen = HashSet::new();
    let mut stack = vec![(vec![a.initial], vec![b.initial])];
    while let Some((x, y)) = stack.pop() {
        if !seen.insert((x.clone(), y.clone())) {
            continue;
        }
        let fx = x.iter().any(|&q| a.finals[q as usize]);
        let fy = y.iter().any(|&q| b.finals[q as usize]);
        if fx != fy {
            return false;
        }
        for &l in &letters {
            let (nx, ny) = (step(&ia, &x, l), step(&ib, &y, l));
            // Both automata are trimmed, so a non-empty set can still reach a final state.
            if nx.is_empty() != ny.is_empty() {
                return false;
            }
            if !nx.is_empty() {
                stack.push((nx, ny));
            }
        }
    }
    true
}

/// A two-terminal automaton with `ε` edges, the form copies are embedded in.
#[derive(Clone, Debug)]
struct ENfa {
    n: u32,
    i: u32,
    f: u32,
    eps: Vec<(u32, u32)>,
    trans: Vec<(u32, Comp, u32)>,
}

impl ENfa {
    /// `a` as a two-terminal automaton: a fresh final terminal reached by `ε` from each final
    /// state, so it can be embedded like any other copy.
    fn from_nfa(a: &Nfa) -> Self {
        let f = a.num_states;
        Self {
            n: f + 1,
            i: a.initial,
            f,
            eps: (0..a.num_states)
                .filter(|&q| a.finals[q as usize])
                .map(|q| (q, f))
                .collect(),
            trans: a.transitions.clone(),
        }
    }

    /// The same language, as the ε-free automaton or its minimal DFA, whichever has fewer
    /// states, still two-terminal (#674). Without this every copy embedded in a larger
    /// automaton keeps its own copies unminimised: `ro`'s largest role reaches 13,817 states,
    /// 73 this way.
    fn minimise(&self, cap: usize) -> Self {
        let a = self.eliminate();
        let best = a.minimised(cap).filter(|m| m.num_states < a.num_states);
        Self::from_nfa(best.as_ref().unwrap_or(&a))
    }

    fn fresh(&mut self) -> u32 {
        self.n += 1;
        self.n - 1
    }

    /// Embed a copy of `other` between `p` and `q`.
    fn embed(&mut self, other: &Self, p: u32, q: u32) {
        let off = self.n;
        self.n += other.n;
        self.eps
            .extend(other.eps.iter().map(|&(a, b)| (a + off, b + off)));
        self.trans
            .extend(other.trans.iter().map(|&(a, l, b)| (a + off, l, b + off)));
        self.eps.push((p, other.i + off));
        self.eps.push((other.f + off, q));
    }

    /// The reversed automaton with every letter inverted.
    fn reversed(&self, inv: impl Fn(Comp) -> Comp) -> Self {
        Self {
            n: self.n,
            i: self.f,
            f: self.i,
            eps: self.eps.iter().map(|&(a, b)| (b, a)).collect(),
            trans: self.trans.iter().map(|&(a, l, b)| (b, inv(l), a)).collect(),
        }
    }

    /// Remove `ε` and trim to useful states.
    fn eliminate(&self) -> Nfa {
        let n = self.n as usize;
        let mut eps_out = vec![Vec::new(); n];
        for &(a, b) in &self.eps {
            eps_out[a as usize].push(b as usize);
        }
        let closure = |s: usize| {
            let mut seen = vec![false; n];
            let mut stack = vec![s];
            seen[s] = true;
            while let Some(v) = stack.pop() {
                for &w in &eps_out[v] {
                    if !seen[w] {
                        seen[w] = true;
                        stack.push(w);
                    }
                }
            }
            seen
        };
        let mut by_src = vec![Vec::new(); n];
        for &(a, l, b) in &self.trans {
            by_src[a as usize].push((l, b));
        }
        let mut trans = HashSet::new();
        let mut finals = vec![false; n];
        for (p, fin) in finals.iter_mut().enumerate() {
            let c = closure(p);
            *fin = c[self.f as usize];
            for (r, &inc) in c.iter().enumerate() {
                if inc {
                    for &(l, b) in &by_src[r] {
                        trans.insert((id(p), l, b));
                    }
                }
            }
        }
        // Trim: reachable from `i` over letters, co-reachable to a final.
        let mut fwd = vec![false; n];
        fwd[self.i as usize] = true;
        let mut stack = vec![self.i as usize];
        let mut out = vec![Vec::new(); n];
        let mut inn = vec![Vec::new(); n];
        for &(a, _, b) in &trans {
            out[a as usize].push(b as usize);
            inn[b as usize].push(a as usize);
        }
        while let Some(v) = stack.pop() {
            for &w in &out[v] {
                if !fwd[w] {
                    fwd[w] = true;
                    stack.push(w);
                }
            }
        }
        let mut bwd = finals.clone();
        let mut stack: Vec<usize> = (0..n).filter(|&s| finals[s]).collect();
        while let Some(v) = stack.pop() {
            for &w in &inn[v] {
                if !bwd[w] {
                    bwd[w] = true;
                    stack.push(w);
                }
            }
        }
        let keep = |s: usize| s == self.i as usize || (fwd[s] && bwd[s]);
        let mut map = vec![u32::MAX; n];
        let mut k = 0u32;
        for (s, slot) in map.iter_mut().enumerate() {
            if keep(s) {
                *slot = k;
                k += 1;
            }
        }
        let mut transitions: Vec<(u32, Comp, u32)> = trans
            .into_iter()
            .filter(|&(a, _, b)| keep(a as usize) && keep(b as usize))
            .map(|(a, l, b)| (map[a as usize], l, map[b as usize]))
            .collect();
        transitions.sort_unstable();
        Nfa {
            num_states: k,
            initial: map[self.i as usize],
            finals: (0..n).filter(|&s| keep(s)).map(|s| finals[s]).collect(),
            transitions,
        }
    }
}

/// #674: the components the encoding can read: a role in any pooled concept, a domain, a range
/// or an assertion, each with its inverse (`B_{R⁻}` serves `∃R`'s back run). A component that
/// occurs only in the `RBox` is never rewritten; its copies inside a reader count in the
/// reader's own states.
fn read_components(o: &InternalOntology, components: &RoleComponents, inv: &[Comp]) -> Vec<bool> {
    let nc = components.len();
    let mut read = vec![false; nc];
    let mut mark = |r: Role| {
        let c = components.of(r);
        read[c as usize] = true;
        read[inv[c as usize] as usize] = true;
    };
    for e in o.concepts.iter_exprs() {
        match e {
            ConceptExpr::Some(r, _)
            | ConceptExpr::All(r, _)
            | ConceptExpr::Min(_, r, _)
            | ConceptExpr::Max(_, r, _)
            | ConceptExpr::SelfRestriction(r) => mark(*r),
            _ => {}
        }
    }
    for ax in &o.axioms {
        match ax {
            Axiom::ObjectPropertyDomain { role, .. }
            | Axiom::ObjectPropertyRange { role, .. }
            | Axiom::ObjectPropertyAssertion { role, .. }
            | Axiom::NegativeObjectPropertyAssertion { role, .. } => mark(*role),
            _ => {}
        }
    }
    read
}

thread_local! {
    static PER_QUERY_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While the returned guard lives, on this thread, an analysis that falls back on `state_cap`
/// is retried with minimised automata and only read roles counted (#674). The CLI's per-query
/// commands (`sat`, `subclass`, `explain`, `sat-expr`, `subclass-expr`, `consistent`,
/// `property-hierarchy`) hold it around their one query, and the reasoner's property-hierarchy
/// functions (#736) and its property disjointness and materialization functions (#739; the
/// CLI's `disjoint` property half and `realize --properties`) hold it themselves, around
/// their consistency decision; `classify`, `realize` and other library callers do not, so
/// their encoding is unchanged. The scope is thread-local: a rayon worker that holds it
/// and steals an unrelated task while it waits runs that task under the scope too, which can
/// change that task's encoding (a minimised retry), never its soundness.
#[must_use = "the scope lasts only while the guard is alive"]
pub fn per_query_scope() -> PerQueryScope {
    PerQueryScope(PER_QUERY_SCOPE.with(|s| s.replace(true)))
}

/// The guard of [`per_query_scope`]; dropping it restores the previous state.
#[derive(Debug)]
pub struct PerQueryScope(bool);

impl Drop for PerQueryScope {
    fn drop(&mut self) {
        PER_QUERY_SCOPE.with(|s| s.set(self.0));
    }
}

/// Whether [`per_query_scope`] is held on this thread.
#[must_use]
pub fn per_query_scope_active() -> bool {
    PER_QUERY_SCOPE.with(std::cell::Cell::get)
}

/// The analysis of one ontology's `RBox`.
#[derive(Clone, Debug)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "independent facts about one analysis (aux chain, regular, state cap, the #674 \
              retry), each read on its own"
)]
pub struct RBoxAnalysis {
    /// The role components.
    pub components: RoleComponents,
    /// Direct super-components (`c ⊑ d`, `c ≠ d`).
    sups: Vec<Vec<Comp>>,
    /// Source chains on components, `(letters, sup)`, length ≥ 2.
    pub chains: Vec<(Vec<Comp>, Comp)>,
    /// Components with a transitivity axiom (or `R∘R ⊑ R`).
    pub transitive: Vec<bool>,
    /// Components whose language contains the empty word.
    pub nullable: Vec<bool>,
    /// Non-simple components.
    pub non_simple: Vec<bool>,
    /// Whether a chain could not be read back from the auxiliary roles ([`Fallback::AuxChain`]).
    pub aux_chain: bool,
    /// Whether the hierarchy is regular on components.
    pub regular: bool,
    /// Uses of a non-simple role outside the profile (axioms and concepts, counted once each),
    /// including those conversion dropped (#692).
    pub out_of_profile: usize,
    /// Both signs of each non-simple component when regular and under the caps.
    /// [`Self::for_encoding`] may omit components outside the reader closure.
    pub automata: HashMap<Comp, Nfa>,
    /// States charged to the budget, counting both signs of each inverse pair.
    pub total_states: usize,
    /// The largest automaton.
    pub max_states: usize,
    /// Whether a state cap was hit.
    pub state_cap: bool,
    /// Whether the automata are the per-query retry's minimised ones (#674,
    /// [`per_query_scope`]).
    pub minimised: bool,
    /// Named roles in a non-simple component (auxiliary roles excluded).
    pub non_simple_roles: usize,
    /// Components over the named, non-auxiliary roles, one per inverse pair.
    pub role_components: usize,
}

impl RBoxAnalysis {
    /// Analyse `o` with the default caps.
    #[must_use]
    pub fn build(o: &InternalOntology) -> Self {
        Self::build_with_caps(o, max_role_states(), max_total_states())
    }

    /// Analyse `o` with explicit caps.
    #[must_use]
    pub fn build_with_caps(o: &InternalOntology, role_cap: usize, total_cap: usize) -> Self {
        Self::analyse(o, role_cap, total_cap, false)
    }

    /// Build only automata reachable from this ontology's encoding. Use
    /// [`Self::build`] for language queries on arbitrary roles. Preserve the
    /// explicit opt-out from state-cap recovery.
    #[must_use]
    pub fn for_encoding(o: &InternalOntology) -> Self {
        Self::analyse(
            o,
            max_role_states(),
            max_total_states(),
            state_cap_retry_enabled(),
        )
    }

    #[allow(clippy::too_many_lines)]
    fn analyse(
        o: &InternalOntology,
        role_cap: usize,
        total_cap: usize,
        for_encoding: bool,
    ) -> Self {
        let num_roles = o.vocabulary.num_roles();
        let aux: Vec<bool> = (0..num_roles)
            .map(|i| {
                let id = RoleId::new(u32::try_from(i).expect("role ids fit in u32"));
                o.vocabulary.role_iri(id).starts_with(AUX_ROLE_PREFIX)
            })
            .collect();
        let is_aux = |r: Role| match r {
            Role::Named(id) | Role::Inverse(id) => aux[id.index() as usize],
        };
        let n = 2 * num_roles;
        let mut edges: Vec<(usize, usize)> = Vec::new();
        let incl = |a: Role, b: Role, edges: &mut Vec<(usize, usize)>| {
            edges.push((signed(a), signed(b)));
            edges.push((signed(a) ^ 1, signed(b) ^ 1));
        };
        let mut transitive_roles = Vec::new();
        let mut reflexive_roles = Vec::new();
        for ax in &o.axioms {
            match ax {
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Role(s),
                    sup,
                } => incl(*s, *sup, &mut edges),
                Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Chain(parts),
                    sup,
                } if parts.len() == 1 => incl(parts[0], *sup, &mut edges),
                Axiom::EquivalentObjectProperties(rs) => {
                    for w in rs.windows(2) {
                        incl(w[0], w[1], &mut edges);
                        incl(w[1], w[0], &mut edges);
                    }
                }
                Axiom::InverseObjectProperties(a, b) => {
                    let binv = flip(*b);
                    incl(*a, binv, &mut edges);
                    incl(binv, *a, &mut edges);
                }
                Axiom::SymmetricRole(r) => {
                    incl(*r, flip(*r), &mut edges);
                    incl(flip(*r), *r, &mut edges);
                }
                Axiom::TransitiveRole(r) => transitive_roles.push(*r),
                Axiom::ReflexiveRole(r) => reflexive_roles.push(*r),
                _ => {}
            }
        }
        let components = RoleComponents::build(n, &edges);
        let nc = components.len();
        let inv: Vec<Comp> = components.inv.clone();
        let mut sups: Vec<HashSet<Comp>> = vec![HashSet::new(); nc];
        for &(a, b) in &edges {
            let (ca, cb) = (components.comp_of[a], components.comp_of[b]);
            if ca != cb {
                sups[ca as usize].insert(cb);
            }
        }
        let sups: Vec<Vec<Comp>> = sups
            .into_iter()
            .map(|s| {
                let mut v: Vec<Comp> = s.into_iter().collect();
                v.sort_unstable();
                v
            })
            .collect();
        let (source, aux_chain) = source_chains(o, &is_aux);
        let chains: Vec<(Vec<Comp>, Comp)> = source
            .into_iter()
            .map(|(parts, sup)| {
                (
                    parts.iter().map(|&r| components.of(r)).collect(),
                    components.of(sup),
                )
            })
            .collect();
        let mut transitive = vec![false; nc];
        for r in transitive_roles {
            let c = components.of(r);
            transitive[c as usize] = true;
            transitive[inv[c as usize] as usize] = true;
        }
        for (parts, sup) in &chains {
            if parts.len() == 2 && parts[0] == *sup && parts[1] == *sup {
                transitive[*sup as usize] = true;
                transitive[inv[*sup as usize] as usize] = true;
            }
        }
        // Non-simple: transitive or a chain's right side, closed upward and under inverse.
        let mut non_simple = transitive.clone();
        for (_, sup) in &chains {
            non_simple[*sup as usize] = true;
            non_simple[inv[*sup as usize] as usize] = true;
        }
        let mut stack: Vec<Comp> = (0..nc).filter(|&c| non_simple[c]).map(id).collect();
        while let Some(c) = stack.pop() {
            for d in sups[c as usize].iter().copied().chain([inv[c as usize]]) {
                if !non_simple[d as usize] {
                    non_simple[d as usize] = true;
                    stack.push(d);
                }
            }
        }
        // Nullable: reflexive, a nullable sub-role, or a chain of nullable letters.
        let mut nullable = vec![false; nc];
        for r in reflexive_roles {
            let c = components.of(r);
            nullable[c as usize] = true;
            nullable[inv[c as usize] as usize] = true;
        }
        loop {
            let mut changed = false;
            for c in 0..nc {
                if !nullable[c] {
                    continue;
                }
                for &d in sups[c].iter().chain([&inv[c]]) {
                    if !nullable[d as usize] {
                        nullable[d as usize] = true;
                        changed = true;
                    }
                }
            }
            for (parts, sup) in &chains {
                if !nullable[*sup as usize] && parts.iter().all(|&p| nullable[p as usize]) {
                    nullable[*sup as usize] = true;
                    nullable[inv[*sup as usize] as usize] = true;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        let regular = regularity(nc, &inv, &sups, &chains, &non_simple);
        // #692: conversion drops these uses (see `drop_enabled`); the ones it dropped still
        // count, so the report and the encoding's fallback see the ontology as it was given.
        let out_of_profile = out_of_profile_uses(o, &components, &non_simple) + dropped_uses(o);
        // Named, non-auxiliary roles: one component per inverse pair.
        let mut pairs_all = HashSet::new();
        let mut non_simple_roles = 0;
        for (i, &is_a) in aux.iter().enumerate() {
            if is_a {
                continue;
            }
            let c = components.comp_of[2 * i];
            pairs_all.insert(c.min(inv[c as usize]));
            if non_simple[c as usize] {
                non_simple_roles += 1;
            }
        }
        let mut out = Self {
            components,
            sups,
            chains,
            transitive,
            nullable,
            non_simple,
            aux_chain,
            regular,
            out_of_profile,
            automata: HashMap::new(),
            total_states: 0,
            max_states: 0,
            state_cap: false,
            minimised: false,
            non_simple_roles,
            role_components: pairs_all.len(),
        };
        if regular {
            let needed = if for_encoding && out.non_simple_roles > 0 && out.fallback().is_none() {
                out.reader_closure(o, &inv)
            } else {
                out.non_simple.clone()
            };
            out.build_automata(&inv, &needed, role_cap, total_cap);
            // #674: a per-query surface retries a `state_cap` fallback with minimised automata,
            // counting only the components the encoding reads. Everything else, and every
            // surface outside the scope, keeps the analysis above unchanged.
            if out.state_cap
                && role_cap > 0
                && total_cap > 0
                && per_query_scope_active()
                && state_cap_retry_enabled()
            {
                let read = read_components(o, &out.components, &inv);
                out.build_minimised(&inv, &needed, &read, role_cap, total_cap);
            }
        }
        out
    }

    /// #674: the encoder requests NFAs only for `read_components`. Follow
    /// every way a role can contribute to one of their languages: inclusions
    /// backwards, chain heads to all legs, and inverse at every step (also
    /// covers mirrored chains). SCCs already identify equivalent roles.
    /// Compute this after the full regularity, nullability and profile checks.
    fn reader_closure(&self, o: &InternalOntology, inv: &[Comp]) -> Vec<bool> {
        let mut needed = read_components(o, &self.components, inv);
        let mut inputs = vec![Vec::new(); needed.len()];
        for (sub, sups) in self.sups.iter().enumerate() {
            for &sup in sups {
                inputs[sup as usize].push(id(sub));
            }
        }
        for (legs, head) in &self.chains {
            inputs[*head as usize].extend_from_slice(legs);
        }
        let mut pending: Vec<_> = (0..needed.len()).filter(|&c| needed[c]).collect();
        while let Some(c) = pending.pop() {
            for &dep in inputs[c].iter().chain([&inv[c]]) {
                let i = dep as usize;
                if !needed[i] {
                    needed[i] = true;
                    pending.push(i);
                }
            }
        }
        needed
    }

    fn build_automata(&mut self, inv: &[Comp], needed: &[bool], role_cap: usize, total_cap: usize) {
        let nc = self.components.len();
        let mut memo: Vec<Option<ENfa>> = vec![None; nc];
        // The ε-NFA bound: copies can grow before elimination trims them.
        let hard = role_cap.saturating_mul(16).max(1024);
        for (c, &keep) in needed.iter().enumerate() {
            if !keep || !self.non_simple[c] {
                continue;
            }
            let Some(e) = self.enfa(id(c), inv, &mut memo, &mut Vec::new(), hard, false) else {
                self.state_cap = true;
                return;
            };
            let nfa = e.eliminate();
            let states = nfa.num_states as usize;
            if states > role_cap {
                self.state_cap = true;
                return;
            }
            self.max_states = self.max_states.max(states);
            // Both signs count (Fable's review of #677, N2): the encoding uses `B_R` for `∀R` and
            // `B_{R⁻}` for the `∃R` back-propagation, so it can hold both.
            self.total_states += states;
            if self.total_states > total_cap {
                self.state_cap = true;
                return;
            }
            self.automata.insert(id(c), nfa);
        }
    }

    /// #674, the per-query retry of a `state_cap` fallback: each retained automaton is
    /// minimised as it is built, before anything copies it, so nothing is built unminimised
    /// past `hard`. Only components in `read` count toward the caps; an indirect dependency
    /// embedded in a reader still needs an automaton under
    /// the ε bound, but adds nothing to the read counts; the unread automata together are held
    /// to [`unread_state_cap`] (64 × `total_cap`), so the retry's automata stay bounded. Any
    /// automaton with the same language encodes correctly, since letters are read through the
    /// hierarchy at match time.
    fn build_minimised(
        &mut self,
        inv: &[Comp],
        needed: &[bool],
        read: &[bool],
        role_cap: usize,
        total_cap: usize,
    ) {
        self.automata.clear();
        self.total_states = 0;
        self.max_states = 0;
        self.state_cap = false;
        self.minimised = true;
        let nc = self.components.len();
        let mut memo: Vec<Option<ENfa>> = vec![None; nc];
        let hard = role_cap.saturating_mul(16).max(1024);
        let unread_cap = unread_state_cap(total_cap);
        let mut unread_states = 0usize;
        for (c, &is_read) in read.iter().enumerate() {
            if !needed[c] || !self.non_simple[c] {
                continue;
            }
            // Every retained non-simple component still gets an automaton, so
            // one that cannot be built under `hard` fails the analysis, read or not.
            let Some(e) = self.enfa(id(c), inv, &mut memo, &mut Vec::new(), hard, true) else {
                self.state_cap = true;
                return;
            };
            if !is_read {
                let nfa = e.eliminate();
                unread_states += nfa.num_states as usize;
                if unread_states > unread_cap {
                    self.state_cap = true;
                    return;
                }
                self.automata.insert(id(c), nfa);
                continue;
            }
            let nfa = e.eliminate();
            let states = nfa.num_states as usize;
            if states > role_cap {
                self.state_cap = true;
                return;
            }
            self.max_states = self.max_states.max(states);
            self.total_states += states;
            if self.total_states > total_cap {
                self.state_cap = true;
                return;
            }
            self.automata.insert(id(c), nfa);
        }
    }

    /// For tests (#674): each non-simple component's automaton built plainly and built
    /// minimised, both ε-eliminated, under a bound large enough for either.
    #[cfg(test)]
    pub(crate) fn plain_and_minimised(&self) -> Vec<(Comp, Nfa, Nfa)> {
        let nc = self.components.len();
        let inv: Vec<Comp> = (0..nc).map(|c| self.components.inverse(id(c))).collect();
        let mut plain: Vec<Option<ENfa>> = vec![None; nc];
        let mut min: Vec<Option<ENfa>> = vec![None; nc];
        let hard = 1 << 22;
        (0..nc)
            .filter(|&c| self.non_simple[c])
            .map(|c| {
                let p = self.enfa(id(c), &inv, &mut plain, &mut Vec::new(), hard, false);
                let m = self.enfa(id(c), &inv, &mut min, &mut Vec::new(), hard, true);
                (
                    id(c),
                    p.expect("fits").eliminate(),
                    m.expect("fits").eliminate(),
                )
            })
            .collect()
    }

    /// The two-terminal automaton of `c`, every non-simple letter but `c` replaced by a copy.
    /// `None` when it grows past `hard` states.
    fn enfa(
        &self,
        c: Comp,
        inv: &[Comp],
        memo: &mut Vec<Option<ENfa>>,
        open: &mut Vec<Comp>,
        hard: usize,
        min: bool,
    ) -> Option<ENfa> {
        if let Some(e) = &memo[c as usize] {
            return Some(e.clone());
        }
        let ic = inv[c as usize];
        if ic != c
            && let Some(e) = &memo[ic as usize]
        {
            let mut r = e.reversed(|l| inv[l as usize]);
            if min {
                r = r.minimise(hard);
            }
            memo[c as usize] = Some(r.clone());
            return Some(r);
        }
        // Regularity makes the dependencies acyclic; a re-entry would not terminate.
        assert!(
            !open.contains(&c),
            "#671: automaton dependency cycle on a regular hierarchy"
        );
        open.push(c);
        let mut e = ENfa {
            n: 2,
            i: 0,
            f: 1,
            eps: Vec::new(),
            trans: vec![(0, c, 1)],
        };
        if self.transitive[c as usize] {
            e.eps.push((1, 0));
        }
        if self.nullable[c as usize] {
            e.eps.push((0, 1));
        }
        // Sub-roles: only non-simple ones need a transition (a letter reads its sub-roles).
        for s in 0..self.components.len() {
            if id(s) != c && self.non_simple[s] && self.sups[s].contains(&c) {
                e.trans.push((0, id(s), 1));
            }
        }
        // `c`'s chains, and its inverse's read backwards: `S₁…Sₙ ⊑ R⁻` is `Sₙ⁻…S₁⁻ ⊑ R` (both
        // when `c` is symmetric).
        let own = self
            .chains
            .iter()
            .filter(|(_, sup)| *sup == c)
            .map(|(p, _)| p.clone());
        let mirrored = self
            .chains
            .iter()
            .filter(|(_, sup)| *sup == ic)
            .map(|(p, _)| {
                p.iter()
                    .rev()
                    .map(|&l| inv[l as usize])
                    .collect::<Vec<Comp>>()
            });
        let chains: Vec<Vec<Comp>> = own.chain(mirrored).collect();
        for parts in &chains {
            if parts.len() == 2 && parts[0] == c && parts[1] == c {
                continue;
            }
            let k = parts.len();
            let (from, to, letters): (u32, u32, &[Comp]) = if parts[0] == c {
                (1, 1, &parts[1..])
            } else if parts[k - 1] == c {
                (0, 0, &parts[..k - 1])
            } else {
                (0, 1, &parts[..])
            };
            let mut cur = from;
            for (j, &l) in letters.iter().enumerate() {
                let next = if j + 1 == letters.len() {
                    to
                } else {
                    e.fresh()
                };
                e.trans.push((cur, l, next));
                cur = next;
            }
        }
        // Substitute non-simple letters by copies; add a parallel ε for nullable simple letters.
        let base: Vec<(u32, Comp, u32)> = std::mem::take(&mut e.trans);
        for (p, l, q) in base {
            if l != c && self.non_simple[l as usize] {
                let sub = self.enfa(l, inv, memo, open, hard, min)?;
                e.embed(&sub, p, q);
            } else {
                e.trans.push((p, l, q));
                if l != c && self.nullable[l as usize] {
                    e.eps.push((p, q));
                }
            }
            if e.n as usize > hard {
                open.pop();
                return None;
            }
        }
        open.pop();
        // #674: minimised before anything copies it, so a larger automaton embeds minimal
        // copies (the per-query retry only).
        let e = if min { e.minimise(hard) } else { e };
        memo[c as usize] = Some(e.clone());
        Some(e)
    }

    /// Whether `r` is non-simple.
    #[must_use]
    pub fn is_non_simple(&self, r: Role) -> bool {
        self.non_simple[self.components.of(r) as usize]
    }

    /// Whether component `b` is below `a` (reflexive, transitive).
    #[must_use]
    pub fn sub_comp(&self, b: Comp, a: Comp) -> bool {
        if a == b {
            return true;
        }
        let mut seen = HashSet::new();
        let mut stack = vec![b];
        while let Some(x) = stack.pop() {
            for &y in &self.sups[x as usize] {
                if y == a {
                    return true;
                }
                if seen.insert(y) {
                    stack.push(y);
                }
            }
        }
        false
    }

    /// The reason this ontology would not be encoded, if any.
    #[must_use]
    pub const fn fallback(&self) -> Option<Fallback> {
        if self.aux_chain {
            Some(Fallback::AuxChain)
        } else if !self.regular {
            Some(Fallback::NonRegular)
        } else if self.out_of_profile > 0 {
            Some(Fallback::OutOfProfile)
        } else if self.state_cap {
            Some(Fallback::StateCap)
        } else {
            None
        }
    }

    /// The report line's content.
    #[must_use]
    pub fn report(&self) -> NonSimpleReport {
        NonSimpleReport {
            components: self.role_components,
            roles: self.non_simple_roles,
            chains: self.chains.len(),
            transitive: (0..self.transitive.len())
                .filter(|&c| self.transitive[c])
                .count(),
            aux_chain: self.aux_chain,
            regular: self.regular,
            states: self.total_states,
            max_role_states: self.max_states,
            out_of_profile: self.out_of_profile,
            state_cap: self.state_cap,
            fallback: self.fallback(),
        }
    }
}

/// The report-only summary (`RUSTDL_NONSIMPLE_REPORT=1`, `rustdl nonsimple-report`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NonSimpleReport {
    /// Role components over named roles, one per inverse pair.
    pub components: usize,
    /// Named roles in a non-simple component.
    pub roles: usize,
    /// Source chains (length ≥ 2).
    pub chains: usize,
    /// Transitive components (signed).
    pub transitive: usize,
    /// Whether a chain could not be read back from the auxiliary roles.
    pub aux_chain: bool,
    /// Whether the hierarchy is regular.
    pub regular: bool,
    /// Automaton states, one sign per inverse pair (0 when not built).
    pub states: usize,
    /// The largest automaton.
    pub max_role_states: usize,
    /// Out-of-profile uses of non-simple roles.
    pub out_of_profile: usize,
    /// Whether a cap was hit.
    pub state_cap: bool,
    /// The fallback, if any.
    pub fallback: Option<Fallback>,
}

impl NonSimpleReport {
    /// `not_needed`, `yes`, or the fallback's name.
    #[must_use]
    pub const fn encodable(&self) -> &'static str {
        match self.fallback {
            Some(f) => f.as_str(),
            None if self.roles == 0 => "not_needed",
            None => "yes",
        }
    }
}

impl fmt::Display for NonSimpleReport {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "nonsimple: components={} roles={} chains={} transitive={} aux_chain={} regular={} \
             states={} max_role_states={} out_of_profile={} state_cap={} encodable={}",
            self.components,
            self.roles,
            self.chains,
            self.transitive,
            self.aux_chain,
            self.regular,
            self.states,
            self.max_role_states,
            self.out_of_profile,
            self.state_cap,
            self.encodable()
        )
    }
}

const fn flip(r: Role) -> Role {
    match r {
        Role::Named(id) => Role::Inverse(id),
        Role::Inverse(id) => Role::Named(id),
    }
}

/// The chain axioms as written: length-2 legs over auxiliary roles are folded back.
/// The source chains, rebuilt from conversion's length-2 legs, and whether that failed
/// ([`Fallback::AuxChain`]). Conversion gives every auxiliary role exactly one producing chain
/// and one consuming chain, as a named leg, and mentions it nowhere else; anything else (a user
/// IRI in the namespace, a sub-ontology missing a leg) makes the rebuilt words unreliable.
fn source_chains(
    o: &InternalOntology,
    is_aux: &dyn Fn(Role) -> bool,
) -> (Vec<(Vec<Role>, Role)>, bool) {
    let mut defs: HashMap<RoleId, Vec<Role>> = HashMap::new();
    let mut producers: HashMap<RoleId, usize> = HashMap::new();
    let mut consumers: HashMap<RoleId, usize> = HashMap::new();
    let mut broken = false;
    let mut tops = Vec::new();
    for ax in &o.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } if parts.len() >= 2 => {
                for &p in parts {
                    match p {
                        Role::Named(id) if is_aux(p) => *consumers.entry(id).or_default() += 1,
                        Role::Inverse(_) if is_aux(p) => broken = true,
                        _ => {}
                    }
                }
                match *sup {
                    Role::Named(id) if is_aux(*sup) => {
                        *producers.entry(id).or_default() += 1;
                        defs.insert(id, parts.clone());
                    }
                    Role::Inverse(_) if is_aux(*sup) => broken = true,
                    _ => tops.push((parts.clone(), *sup)),
                }
            }
            other => {
                if axiom_roles(other).into_iter().any(is_aux) {
                    broken = true;
                }
            }
        }
    }
    let in_concepts = o.concepts.iter_exprs().any(|x| match x {
        ConceptExpr::Some(r, _)
        | ConceptExpr::All(r, _)
        | ConceptExpr::Min(_, r, _)
        | ConceptExpr::Max(_, r, _)
        | ConceptExpr::SelfRestriction(r) => is_aux(*r),
        _ => false,
    });
    let used: HashSet<RoleId> = producers.keys().chain(consumers.keys()).copied().collect();
    if in_concepts
        || used
            .iter()
            .any(|id| producers.get(id) != Some(&1) || consumers.get(id) != Some(&1))
    {
        broken = true;
    }
    let mut out = Vec::new();
    'chains: for (parts, sup) in tops {
        let mut word = Vec::new();
        let mut stack: Vec<Role> = parts.into_iter().rev().collect();
        let mut steps = 0usize;
        while let Some(r) = stack.pop() {
            steps += 1;
            if steps > 10_000 {
                broken = true;
                continue 'chains;
            }
            if is_aux(r) {
                let Some(d) = defs.get(&r.role_id()) else {
                    broken = true;
                    continue 'chains;
                };
                stack.extend(d.iter().rev().copied());
            } else {
                word.push(r);
            }
        }
        out.push((word, sup));
    }
    (out, broken)
}

/// The roles an axiom other than a chain names (declarations excluded).
fn axiom_roles(ax: &Axiom) -> Vec<Role> {
    match ax {
        Axiom::SubObjectPropertyOf { sub, sup } => {
            let mut v = match sub {
                SubRolePath::Role(r) => vec![*r],
                SubRolePath::Chain(p) => p.clone(),
            };
            v.push(*sup);
            v
        }
        Axiom::EquivalentObjectProperties(rs) | Axiom::DisjointObjectProperties(rs) => rs.clone(),
        Axiom::InverseObjectProperties(a, b) => vec![*a, *b],
        Axiom::ObjectPropertyDomain { role, .. }
        | Axiom::ObjectPropertyRange { role, .. }
        | Axiom::ObjectPropertyAssertion { role, .. }
        | Axiom::NegativeObjectPropertyAssertion { role, .. } => vec![*role],
        Axiom::TransitiveRole(r)
        | Axiom::SymmetricRole(r)
        | Axiom::AsymmetricRole(r)
        | Axiom::ReflexiveRole(r)
        | Axiom::IrreflexiveRole(r)
        | Axiom::FunctionalRole(r)
        | Axiom::InverseFunctionalRole(r) => vec![*r],
        Axiom::DeclareObjectProperty(_)
        | Axiom::SubClassOf { .. }
        | Axiom::EquivalentClasses(_)
        | Axiom::DisjointClasses(_)
        | Axiom::DisjointUnion { .. }
        | Axiom::ClassAssertion { .. }
        | Axiom::SameIndividual(_)
        | Axiom::DifferentIndividuals(_)
        | Axiom::DeclareClass(_)
        | Axiom::DeclareNamedIndividual(_) => Vec::new(),
    }
}

/// #692 `RUSTDL_NONSIMPLE_DROP` (**default OFF**; `=1` opts in): conversion drops every
/// axiom that applies a cardinality-like restriction to a non-simple role, and records it
/// in `dropped`.
///
/// OWL 2 DL forbids these (Structural Specification §11.2, the restriction on simple
/// roles): `Functional`, `InverseFunctional`, `Asymmetric`, `Irreflexive` or
/// `DisjointObjectProperties` on a non-simple role, and `≤n r` with `n ≥ 1`, `≥n r` with
/// `n ≥ 2`, or `Self(r)` on one (`≤0 r.C`, that is `∀r.¬C`, is allowed and kept). `HermiT`
/// refuses such an ontology. The in-profile part of a dropped axiom is kept (see
/// `salvage`). Dropping an axiom weakens the theory, so every positive answer stays sound.
///
/// Off by default: the default keeps the axioms and only stops the saturator's functional
/// merge on non-simple roles (`owl_dl_saturation::func_merge_simple_only_enabled`), which
/// keeps more answers; either way [`flag_out_of_profile_uses`] counts the axioms in
/// `InternalOntology::nonsimple_out_of_profile`, and a non-zero count voids
/// `completeness_guaranteed`.
#[must_use]
pub fn drop_enabled() -> bool {
    std::env::var_os("RUSTDL_NONSIMPLE_DROP").is_some_and(|v| v == "1")
}

/// Whether any role can be non-simple: some role is transitive or the right side of a
/// chain. When not, the simple / non-simple analysis can be skipped.
#[must_use]
pub fn may_have_non_simple_roles(o: &InternalOntology) -> bool {
    o.axioms.iter().any(|ax| {
        matches!(
            ax,
            Axiom::TransitiveRole(_)
                | Axiom::SubObjectPropertyOf {
                    sub: SubRolePath::Chain(_),
                    ..
                }
        )
    })
}

/// #692: count the axioms that restrict a non-simple role out of profile (see
/// [`drop_enabled`]) into `o.nonsimple_out_of_profile`, and, when `drop` is set, remove
/// them, each recorded in `o.dropped` under its axiom kind (keeping their in-profile part
/// under `RUSTDL_SALVAGE_DROPPED_CONJUNCTS`). Returns the count. Cheap when no role is
/// transitive or the right side of a chain: then no role is non-simple.
pub fn flag_out_of_profile_uses(o: &mut InternalOntology, drop: bool) -> usize {
    if !may_have_non_simple_roles(o) {
        return 0;
    }
    // Caps of 0: only the simple / non-simple split is read, not the automata.
    let a = RBoxAnalysis::build_with_caps(o, 0, 0);
    if a.out_of_profile == 0 {
        return 0;
    }
    let ns = |r: &Role| a.is_non_simple(*r);
    let count = o
        .axioms
        .iter()
        .filter(|ax| out_of_profile_kind(ax, &o.concepts, &ns).is_some())
        .count();
    o.nonsimple_out_of_profile += count;
    if !drop || count == 0 {
        return count;
    }
    let salvage_on = crate::convert::salvage_dropped_conjuncts_enabled();
    let mut kept = Vec::with_capacity(o.axioms.len());
    let mut salvaged = Vec::new();
    for ax in std::mem::take(&mut o.axioms) {
        if let Some(kind) = out_of_profile_kind(&ax, &o.concepts, &ns) {
            o.dropped.record(format!("{kind}{DROP_SUFFIX}"));
            if salvage_on {
                salvaged.extend(salvage(&ax, &mut o.concepts, &ns));
            }
        } else {
            kept.push(ax);
        }
    }
    if !salvaged.is_empty() {
        let mut present: HashSet<Axiom> = kept.iter().cloned().collect();
        for ax in salvaged {
            if present.insert(ax.clone()) {
                kept.push(ax);
            }
        }
    }
    o.axioms = kept;
    count
}

/// #692: how many out-of-profile uses conversion dropped (recorded by
/// [`flag_out_of_profile_uses`] with `drop`).
fn dropped_uses(o: &InternalOntology) -> usize {
    o.dropped
        .by_kind()
        .iter()
        .filter(|(k, _)| k.ends_with(DROP_SUFFIX))
        .map(|(_, n)| usize::try_from(*n).unwrap_or(usize::MAX))
        .sum()
}

/// The `dropped` kind suffix of [`flag_out_of_profile_uses`].
const DROP_SUFFIX: &str = ": restriction on a non-simple property (#692)";

/// Whether the concept `c` restricts a non-simple role out of profile anywhere inside it:
/// `≤n r` with `n ≥ 1`, `≥n r` with `n ≥ 2`, or `Self(r)`. `≤0 r.C` is `∀r.¬C`, which OWL 2
/// DL allows on any role (and `ObjectExactCardinality(0 …)` lowers to it), so it is kept.
fn concept_out_of_profile(
    c: ConceptId,
    concepts: &crate::ir::ConceptPool,
    ns: &dyn Fn(&Role) -> bool,
) -> bool {
    let mut stack: Vec<ConceptId> = vec![c];
    let mut seen = HashSet::new();
    while let Some(c) = stack.pop() {
        if !seen.insert(c) {
            continue;
        }
        match concepts.get(c) {
            ConceptExpr::Min(n, r, d) => {
                if *n >= 2 && ns(r) {
                    return true;
                }
                stack.push(*d);
            }
            ConceptExpr::Max(n, r, d) => {
                if *n >= 1 && ns(r) {
                    return true;
                }
                stack.push(*d);
            }
            ConceptExpr::SelfRestriction(r) if ns(r) => return true,
            ConceptExpr::Not(d) | ConceptExpr::Some(_, d) | ConceptExpr::All(_, d) => {
                stack.push(*d);
            }
            ConceptExpr::And(ds) | ConceptExpr::Or(ds) => stack.extend(ds.iter()),
            _ => {}
        }
    }
    false
}

/// The axiom kind if `ax` restricts a non-simple role out of profile, else `None`.
fn out_of_profile_kind(
    ax: &Axiom,
    concepts: &crate::ir::ConceptPool,
    ns: &dyn Fn(&Role) -> bool,
) -> Option<&'static str> {
    let in_concepts = |roots: &[ConceptId]| -> bool {
        roots
            .iter()
            .any(|c| concept_out_of_profile(*c, concepts, ns))
    };
    match ax {
        Axiom::FunctionalRole(r) if ns(r) => Some("FunctionalObjectProperty"),
        Axiom::InverseFunctionalRole(r) if ns(r) => Some("InverseFunctionalObjectProperty"),
        Axiom::AsymmetricRole(r) if ns(r) => Some("AsymmetricObjectProperty"),
        Axiom::IrreflexiveRole(r) if ns(r) => Some("IrreflexiveObjectProperty"),
        Axiom::DisjointObjectProperties(rs) if rs.iter().any(ns) => {
            Some("DisjointObjectProperties")
        }
        Axiom::SubClassOf { sub, sup } if in_concepts(&[*sub, *sup]) => Some("SubClassOf"),
        Axiom::EquivalentClasses(cs) if in_concepts(cs) => Some("EquivalentClasses"),
        Axiom::DisjointClasses(cs) if in_concepts(cs) => Some("DisjointClasses"),
        Axiom::DisjointUnion { members, .. } if in_concepts(members) => Some("DisjointUnion"),
        Axiom::ObjectPropertyDomain { domain: c, .. } if in_concepts(&[*c]) => {
            Some("ObjectPropertyDomain")
        }
        Axiom::ObjectPropertyRange { range: c, .. } if in_concepts(&[*c]) => {
            Some("ObjectPropertyRange")
        }
        Axiom::ClassAssertion { class: c, .. } if in_concepts(&[*c]) => Some("ClassAssertion"),
        _ => None,
    }
}

/// #692 salvage (under `RUSTDL_SALVAGE_DROPPED_CONJUNCTS`, as #180's): the consequences of a
/// dropped axiom `ax` that hold without its out-of-profile part, each a weakening of `ax`.
///
/// - `C ⊑ D₁ ⊓ … ⊓ Dₙ` with `C` in profile keeps `C ⊑ Dᵢ` for each `Dᵢ` in profile (a left
///   side is never weakened: dropping a conjunct there would strengthen the axiom);
/// - `EquivalentClasses` keeps the equivalence of its in-profile members, and `M ⊑ Dᵢ` for
///   each in-profile member `M` and in-profile conjunct `Dᵢ` of a member out of profile;
/// - `DisjointClasses` and `DisjointObjectProperties` keep the in-profile members / simple
///   roles, when two or more remain; `DisjointUnion(C, …)` keeps the pairwise disjointness
///   of its in-profile members and `Dᵢ ⊑ C` for each of them;
/// - a domain, range or class assertion keeps its in-profile conjuncts.
fn salvage(
    ax: &Axiom,
    concepts: &mut crate::ir::ConceptPool,
    ns: &dyn Fn(&Role) -> bool,
) -> Vec<Axiom> {
    let clean =
        |c: ConceptId, concepts: &crate::ir::ConceptPool| !concept_out_of_profile(c, concepts, ns);
    let clean_conjuncts = |c: ConceptId, concepts: &crate::ir::ConceptPool| -> Vec<ConceptId> {
        match concepts.get(c) {
            ConceptExpr::And(ds) => ds.iter().copied().filter(|d| clean(*d, concepts)).collect(),
            _ => Vec::new(),
        }
    };
    let mut out = Vec::new();
    match ax {
        Axiom::SubClassOf { sub, sup } if clean(*sub, concepts) => {
            for d in clean_conjuncts(*sup, concepts) {
                out.push(Axiom::SubClassOf { sub: *sub, sup: d });
            }
        }
        Axiom::EquivalentClasses(cs) => {
            let (whole, partial): (Vec<ConceptId>, Vec<ConceptId>) =
                cs.iter().partition(|c| clean(**c, concepts));
            for m in partial {
                for d in clean_conjuncts(m, concepts) {
                    for &w in &whole {
                        out.push(Axiom::SubClassOf { sub: w, sup: d });
                    }
                }
            }
            if whole.len() >= 2 {
                out.push(Axiom::EquivalentClasses(whole));
            }
        }
        Axiom::DisjointClasses(cs) => {
            let kept: Vec<ConceptId> = cs.iter().copied().filter(|c| clean(*c, concepts)).collect();
            if kept.len() >= 2 {
                out.push(Axiom::DisjointClasses(kept));
            }
        }
        Axiom::DisjointUnion { class, members } => {
            let kept: Vec<ConceptId> = members
                .iter()
                .copied()
                .filter(|c| clean(*c, concepts))
                .collect();
            let named = concepts.atomic(*class);
            for &m in &kept {
                out.push(Axiom::SubClassOf { sub: m, sup: named });
            }
            if kept.len() >= 2 {
                out.push(Axiom::DisjointClasses(kept));
            }
        }
        Axiom::DisjointObjectProperties(rs) => {
            let kept: Vec<Role> = rs.iter().copied().filter(|r| !ns(r)).collect();
            if kept.len() >= 2 {
                out.push(Axiom::DisjointObjectProperties(kept));
            }
        }
        Axiom::ObjectPropertyDomain { role, domain } => {
            for d in clean_conjuncts(*domain, concepts) {
                out.push(Axiom::ObjectPropertyDomain {
                    role: *role,
                    domain: d,
                });
            }
        }
        Axiom::ObjectPropertyRange { role, range } => {
            for d in clean_conjuncts(*range, concepts) {
                out.push(Axiom::ObjectPropertyRange {
                    role: *role,
                    range: d,
                });
            }
        }
        Axiom::ClassAssertion { class, individual } => {
            for d in clean_conjuncts(*class, concepts) {
                out.push(Axiom::ClassAssertion {
                    class: d,
                    individual: *individual,
                });
            }
        }
        _ => {}
    }
    out
}

/// Uses of a non-simple role the encoding has no rule for, counted once per axiom or concept.
fn out_of_profile_uses(o: &InternalOntology, comps: &RoleComponents, non_simple: &[bool]) -> usize {
    let ns = |r: &Role| non_simple[comps.of(*r) as usize];
    let mut count = 0;
    let mut roots: Vec<ConceptId> = Vec::new();
    for ax in o.axioms.iter().chain(&o.builtin) {
        match ax {
            Axiom::FunctionalRole(r)
            | Axiom::InverseFunctionalRole(r)
            | Axiom::AsymmetricRole(r)
            | Axiom::IrreflexiveRole(r)
                if ns(r) =>
            {
                count += 1;
            }
            Axiom::DisjointObjectProperties(rs) if rs.iter().any(ns) => count += 1,
            Axiom::SubClassOf { sub, sup } => roots.extend([*sub, *sup]),
            Axiom::EquivalentClasses(cs) | Axiom::DisjointClasses(cs) => roots.extend(cs),
            Axiom::DisjointUnion { members, .. } => roots.extend(members),
            Axiom::ObjectPropertyDomain { domain: c, .. }
            | Axiom::ObjectPropertyRange { range: c, .. }
            | Axiom::ClassAssertion { class: c, .. } => roots.push(*c),
            _ => {}
        }
    }
    let mut seen = HashSet::new();
    while let Some(c) = roots.pop() {
        if !seen.insert(c) {
            continue;
        }
        match o.concepts.get(c) {
            ConceptExpr::Min(n, r, d) => {
                if *n >= 2 && ns(r) {
                    count += 1;
                }
                roots.push(*d);
            }
            ConceptExpr::Max(_, r, d) => {
                if ns(r) {
                    count += 1;
                }
                roots.push(*d);
            }
            ConceptExpr::SelfRestriction(r) if ns(r) => count += 1,
            ConceptExpr::Not(d) | ConceptExpr::Some(_, d) | ConceptExpr::All(_, d) => {
                roots.push(*d);
            }
            ConceptExpr::And(ds) | ConceptExpr::Or(ds) => roots.extend(ds.iter()),
            _ => {}
        }
    }
    count
}

/// HKS regularity on components: the graph on inverse pairs, with an edge for every letter that
/// must be below a chain's right side and for every non-simple sub-role, is acyclic.
fn regularity(
    nc: usize,
    inv: &[Comp],
    sups: &[Vec<Comp>],
    chains: &[(Vec<Comp>, Comp)],
    non_simple: &[bool],
) -> bool {
    let pair = |c: Comp| c.min(inv[c as usize]);
    let mut out: Vec<HashSet<Comp>> = vec![HashSet::new(); nc];
    for (s, ups) in sups.iter().enumerate() {
        if !non_simple[s] {
            continue;
        }
        for &r in ups {
            let (ps, pr) = (pair(id(s)), pair(r));
            if ps != pr {
                out[ps as usize].insert(pr);
            }
        }
    }
    for (parts, sup) in chains {
        let r = *sup;
        let k = parts.len();
        let below: &[Comp] = if k == 2 && parts[0] == r && parts[1] == r {
            &[]
        } else if parts[0] == r && parts[k - 1] == r {
            return false;
        } else if parts[0] == r {
            &parts[1..]
        } else if parts[k - 1] == r {
            &parts[..k - 1]
        } else {
            parts
        };
        for &s in below {
            if pair(s) == pair(r) {
                return false;
            }
            out[pair(s) as usize].insert(pair(r));
        }
    }
    // Cycle check (iterative DFS, three colours).
    let mut colour = vec![0u8; nc];
    for s in 0..nc {
        if colour[s] != 0 {
            continue;
        }
        let mut stack: Vec<(usize, Vec<Comp>)> = vec![(s, out[s].iter().copied().collect())];
        colour[s] = 1;
        while let Some((v, rest)) = stack.last_mut() {
            if let Some(w) = rest.pop() {
                let w = w as usize;
                match colour[w] {
                    1 => return false,
                    0 => {
                        colour[w] = 1;
                        let next = out[w].iter().copied().collect();
                        stack.push((w, next));
                    }
                    _ => {}
                }
            } else {
                colour[*v] = 2;
                stack.pop();
            }
        }
    }
    true
}

#[cfg(test)]
mod semantics_tests;
#[cfg(test)]
mod tests;
