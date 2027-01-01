//! Class hierarchy computation — naive O(n²) baseline.
//!
//! For each ordered pair `(C, D)` of named classes in the input,
//! decide `C ⊑ D` via the standard satisfiability reduction
//! ([`crate::is_subclass_of_internal`]). The full pairwise matrix is
//! retained; convenience accessors derive equivalence classes, the
//! Hasse-direct super-class relation, and the set of classes
//! equivalent to `⊥` (unsatisfiable).
//!
//! This is *correct* but not fast — every pair triggers a fresh
//! pipeline pass (axiom expansion + NNF + absorption + tableau).
//! Phase 6's consequence-based saturation engine is the planned
//! acceleration.

mod path_domains;
pub mod session;

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use fixedbitset::FixedBitSet;
use horned_owl::model::ForIRI;
use horned_owl::ontology::set::SetOntology;

use owl_dl_core::convert::convert_ontology;
use owl_dl_core::{
    Axiom, ConceptExpr, ConceptId, ConceptPool, InternalOntology, Role, RoleId, SubRolePath,
};
use owl_dl_saturation::saturate;

use crate::second_try::{PRECHECK_CUT, PrecheckCut, Started, settled, with_second_try};
use crate::{PreparedOntology, ReasonError};

/// `(i, j, entailed, used_saturation, timed_out, depth_capped)` — one entry per
/// pairwise subsumption check returned from the parallel work loop.
/// `depth_capped` (#288) is meaningful only with `timed_out`.
/// `(i, j, entailed, used_saturation, timed_out, depth_capped, no_verdict)`.
type PairResult = (usize, usize, bool, bool, bool, bool, bool);

// ─── BEGIN report-position ↔ ClassId conversion boundary ─────────────────
//
// Everything between these sentinels is the ONLY code in this file allowed to
// spell a raw `ClassId::new(...)` or `id.index() as usize`. The
// `report_positions_are_never_cast_to_class_ids` test in
// `tests/dkey_id_aliasing.rs` enforces that mechanically — a new raw cast
// anywhere else in this file is a test failure with a pointer back here.

/// The *reportable* named classes, in vocabulary interning order, together
/// with the **bijection** between a position in that reported vector and the
/// internal [`owl_dl_core::ClassId`] it stands for.
///
/// The reported vector excludes the synthetic `DKey(range)` filler classes
/// introduced by the integer-facet data lowering
/// ([`owl_dl_core::DKEY_IRI_PREFIX`]): they participate in the internal
/// saturation/tableau reasoning (their told-subsumptions relay datatype
/// containment through the existential machinery) but are NOT user
/// classes, so they must never appear in the classified hierarchy, the
/// unsatisfiable set, or any closure diff.
///
/// # SOUNDNESS: a report position is NOT a `ClassId`
///
/// Because `DKey`s are *removed*, report position `i` equals `ClassId::new(i)`
/// only while every `DKey` id happens to sit above every user class. That
/// holds for ontologies whose every named class is `Declaration`-ed (all
/// `DeclareClass` components sort before any axiom, so their ids are handed
/// out first), and it does NOT hold in general — an undeclared class first
/// mentioned in an axiom that sorts after a DKey-minting one lands *above*
/// the `DKey`. Every reported class above such a `DKey` then read its
/// subsumption row off a neighbour, producing FALSE POSITIVES in the public
/// `classify()` (see `tests/dkey_id_aliasing.rs`).
///
/// So: this type owns the mapping in both directions and is the ONLY
/// sanctioned way to cross between the two spaces —
/// [`ReportedClasses::class_id`] and [`ReportedClasses::report_pos`].
/// Re-deriving either with a raw `ClassId::new(i)` / `id.index() as usize`
/// re-arms the bug silently; the
/// `report_positions_are_never_cast_to_class_ids` test in this file rejects
/// those spellings mechanically.
struct ReportedClasses {
    /// Report position → class IRI.
    iris: Vec<String>,
    /// Report position → internal class id.
    ids: Vec<owl_dl_core::ClassId>,
    /// Internal class-id index → report position; `None` for a `DKey`.
    /// Length is `vocabulary.num_classes()`, so ids at or beyond that
    /// (Tseitin / existential-marker synthetics) are out of range entirely.
    pos_of_id: Vec<Option<u32>>,
}

impl ReportedClasses {
    /// Walk the whole class-id space once, recording the reportable classes
    /// and both directions of the mapping.
    fn collect(internal: &InternalOntology) -> Self {
        let num_class_ids = internal.vocabulary.num_classes();
        let mut iris = Vec::with_capacity(num_class_ids);
        let mut ids = Vec::with_capacity(num_class_ids);
        let mut pos_of_id = Vec::with_capacity(num_class_ids);
        for i in 0..num_class_ids {
            let id = owl_dl_core::ClassId::new(u32::try_from(i).expect("class count fits in u32"));
            let iri = internal.vocabulary.class_iri(id);
            if owl_dl_core::is_hidden_class_iri(iri) {
                pos_of_id.push(None);
                continue;
            }
            pos_of_id.push(Some(
                u32::try_from(iris.len()).expect("class count fits in u32"),
            ));
            iris.push(iri.to_owned());
            ids.push(id);
        }
        Self {
            iris,
            ids,
            pos_of_id,
        }
    }

    /// Number of reported classes — the `n` every report-space vector,
    /// bitset row, and index map is sized by.
    fn len(&self) -> usize {
        self.iris.len()
    }

    /// The reported class IRIs, in report order.
    fn iris(&self) -> &[String] {
        &self.iris
    }

    /// Size of the internal class-id space (reported classes + `DKey`s).
    /// Ids at or beyond this are Tseitin / existential-marker synthetics.
    fn num_class_ids(&self) -> usize {
        self.pos_of_id.len()
    }

    /// Report position → internal class id.
    ///
    /// # Panics
    /// If `report_pos` is not a valid report position.
    fn class_id(&self, report_pos: usize) -> owl_dl_core::ClassId {
        self.ids[report_pos]
    }

    /// Internal class id → report position. `None` for a `DKey` filler class
    /// and for any synthetic id beyond the class vocabulary.
    fn report_pos(&self, id: owl_dl_core::ClassId) -> Option<usize> {
        self.pos_of_id
            .get(id.index() as usize)
            .copied()
            .flatten()
            .map(|p| p as usize)
    }

    /// `true` iff `id` lies past the end of the class vocabulary — a Tseitin
    /// or existential-marker synthetic. Callers walking an ASCENDING id
    /// sequence (e.g. `Subsumers::subsumers_of`) may stop at the first such
    /// id. This is an id-space vs id-space comparison; it is NOT a substitute
    /// for [`ReportedClasses::report_pos`], because a `DKey` id may sit
    /// anywhere *inside* the vocabulary.
    fn beyond_vocabulary(&self, id: owl_dl_core::ClassId) -> bool {
        id.index() as usize >= self.num_class_ids()
    }
}

// ─── END report-position ↔ ClassId conversion boundary ───────────────────

/// Row-major subsumption matrix backing [`Classification::entails`].
///
/// `Dense` is the historical `Vec<FixedBitSet>` (n×n bits, O(1)
/// contains) — used for every ontology up to [`dense_max`] classes,
/// keeping the whole curated corpus on the byte-identical dense path
/// and the EL niche fast. `Sparse` stores each row as an
/// ASCENDING-sorted `Vec<u32>` of subsumer ids (O(log k) contains) —
/// used only for giants where the dense n×n bitset is intractable
/// (`ore_ont_868`: 981k classes ⇒ 112 GB dense vs a few hundred MB
/// sparse; the accessors then iterate rows O(k) instead of scanning
/// `0..n`, collapsing the O(n²) hierarchy print).
///
/// In BOTH arms, unsatisfiable classes' rows are ELIDED (left empty) —
/// the trivial "⊥ ⊑ everything" fill (previously `insert_range(..n)`;
/// on 868 a single such row is 122 MB) is reintroduced solely by the
/// [`Classification::entails`] choke-point.
#[derive(Debug, Clone)]
enum EntailmentMatrix {
    Dense(Vec<FixedBitSet>),
    Sparse(Vec<Vec<u32>>),
}

/// Largest class count that still uses the [`EntailmentMatrix::Dense`]
/// arm. The largest curated fixture is go-basic (~52k classes); 60k
/// keeps every curated fixture on the byte-identical dense path
/// (≤ 450 MB) while every ORE giant (≫ 100k classes) goes sparse.
///
/// Test-only override: `RUSTDL_CLASSIFY_DENSE_MAX` — used by the
/// dense-vs-sparse identity gates
/// (`tests/sparse_classification_identity.rs`, and the galen/sio
/// self-diff) to force the sparse arm on small inputs. Not a user knob.
fn dense_max() -> usize {
    std::env::var("RUSTDL_CLASSIFY_DENSE_MAX")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(60_000)
}

/// Hoisted Hasse (direct-subsumer) reduction (`RUSTDL_FAST_DIRECT_SUBSUMERS`).
/// **Default OFF** (set `=1` to opt in).
///
/// [`Classification::direct_subsumers`] re-derives the transitive reduction from
/// scratch on every call: `O(k²)` [`Classification::entails`] probes for a class
/// with `k` strict supers, and — because an unsatisfiable subject's row is elided —
/// a full `O(n²)` scan for *each* unsatisfiable class. On `ore_ont_10125`
/// (73 449 classes, 1 111 855 subsumptions, 6 unsatisfiable) reasoning finishes in
/// ~15 s and the CLI then spends >385 s in the `direct` emission loop.
///
/// With the flag on, the shared work is hoisted into a `OnceLock` index built on
/// the first call: each class's strict supers once, plus the set of *maximal*
/// satisfiable classes (which is, by the elided-row semantics, the answer for
/// EVERY unsatisfiable subject — so the `O(n²)` scan happens at most once instead
/// of once per unsatisfiable class). Output — membership AND ascending order — is
/// unchanged; see `direct_subsumers` for the equivalence argument.
fn fast_direct_subsumers_enabled() -> bool {
    // DEFAULT ON since 0.4.7 (`=0` reverts). Verdict-preserving: output membership AND
    // ascending order are unchanged (an ordering sabotage is one of the four canaries),
    // and it takes `ore_ont_10125` from DNF at 900 s to 14.70 s complete.
    std::env::var_os("RUSTDL_FAST_DIRECT_SUBSUMERS").is_none_or(|v| v != "0")
}

/// Hoisted state behind [`fast_direct_subsumers_enabled`]. Built once per
/// [`Classification`], lazily, from the already-materialized entailment matrix.
#[derive(Debug, Clone)]
struct DirectSubsumerIndex {
    /// `strict[i]` = the STRICT supers of `i` (`i ⊑ j`, `j ≠ i`, `j ⋢ i`), ascending.
    /// Empty for unsatisfiable `i` — their rows are elided, so their strict-super
    /// set is not row-derivable and is handled by `minimal_sat` instead.
    strict: Vec<Vec<u32>>,
    /// The satisfiable classes that have no strict satisfiable *sub*class — i.e. the
    /// MINIMAL ones. `⊥` sits at the bottom of the hierarchy, so these are exactly
    /// the Hasse-direct supers of any UNSATISFIABLE subject. Ascending.
    minimal_sat: Vec<u32>,
}

impl DirectSubsumerIndex {
    /// #688: the direct supers among `supers` (some class's strict supers),
    /// ascending, **assuming the satisfiable rows are transitive**.
    ///
    /// On a transitive matrix `k ∈ strict(m)` implies `strict(k) ⊊ strict(m)`, so
    /// `|strict(k)| < |strict(m)|`. Visiting `supers` by decreasing `|strict|`,
    /// a non-direct `k` is therefore always preceded by a DIRECT `m` with
    /// `k ∈ strict(m)` (follow the covering supers upward; `|strict|` grows at
    /// each step), so `k` is direct iff no direct found so far covers it. Each
    /// test is a binary search in an ascending `strict` row, and no per-subject
    /// `n`-bit set is allocated. Equivalent classes are not in each other's
    /// `strict`, so both stay, as before.
    ///
    /// Only a direct with a strictly LARGER `|strict|` can cover `k` (an equal
    /// size cannot hold `k`, by the inclusion above), so each candidate is
    /// tested only against those: a wide equivalence group of directs costs no
    /// tests at all. A class with many directs of distinct sizes is still
    /// quadratic in them, so past [`Self::DIRECTS_OF_BUDGET`] tests per super
    /// this gives up and returns `None`; the caller then runs the union pass.
    ///
    /// On a NON-transitive matrix this can keep a non-direct super (a true but
    /// indirect subsumption); callers gate it on
    /// [`Classification::skip_covered_supers`].
    fn directs_of(&self, supers: &[u32]) -> Option<Vec<u32>> {
        let len = |k: u32| self.strict[k as usize].len();
        // All supers the same size (e.g. one equivalence group): none can cover
        // another, so all are direct; skip the sort.
        if let Some(&first) = supers.first()
            && supers.iter().all(|&k| len(k) == len(first))
        {
            return Some(supers.to_vec());
        }
        let mut order: Vec<u32> = supers.to_vec();
        // Stable: ties keep ascending id (a tie can never cover the other).
        order.sort_by_key(|&k| std::cmp::Reverse(len(k)));
        // Directs found so far, in non-increasing `|strict|` order.
        let mut directs: Vec<(usize, u32)> = Vec::new();
        let mut budget = Self::DIRECTS_OF_BUDGET.saturating_mul(supers.len().max(1));
        for k in order {
            let lk = len(k);
            let mut covered = false;
            for &(_, m) in directs.iter().take_while(|&&(lm, _)| lm > lk) {
                if budget == 0 {
                    return None;
                }
                budget -= 1;
                if self.strict[m as usize].binary_search(&k).is_ok() {
                    covered = true;
                    break;
                }
            }
            if !covered {
                directs.push((lk, k));
            }
        }
        let mut out: Vec<u32> = directs.into_iter().map(|(_, k)| k).collect();
        out.sort_unstable();
        Some(out)
    }

    /// Covering tests allowed per strict super in [`Self::directs_of`] before
    /// it falls back to the union pass.
    const DIRECTS_OF_BUDGET: usize = 32;
}

impl EntailmentMatrix {
    /// `Dense` iff `n <= dense_max()`, else `Sparse`. Chosen once per
    /// classification build.
    fn new(n: usize) -> Self {
        if n <= dense_max() {
            Self::Dense((0..n).map(|_| FixedBitSet::with_capacity(n)).collect())
        } else {
            Self::Sparse(vec![Vec::new(); n])
        }
    }

    /// Record `classes[i] ⊑ classes[j]`. Idempotent. Sparse rows stay
    /// ascending: an in-order append is O(1); an out-of-order insert is
    /// O(k) (rows are small — ~16 supers/class on the giants this arm
    /// serves).
    fn insert(&mut self, i: usize, j: usize) {
        match self {
            Self::Dense(rows) => rows[i].insert(j),
            Self::Sparse(rows) => {
                let j = u32::try_from(j).expect("class index fits in u32");
                let row = &mut rows[i];
                match row.last() {
                    Some(&last) if last < j => row.push(j),
                    None => row.push(j),
                    Some(&last) if last == j => {}
                    _ => {
                        if let Err(pos) = row.binary_search(&j) {
                            row.insert(pos, j);
                        }
                    }
                }
            }
        }
    }

    /// True iff row `i` records `j` as a super. UNSAT rows are elided,
    /// so callers other than [`Classification::entails`] are forbidden —
    /// a raw row read would lose "⊥ ⊑ everything".
    fn row_contains(&self, i: usize, j: usize) -> bool {
        match self {
            Self::Dense(rows) => rows[i].contains(j),
            Self::Sparse(rows) => u32::try_from(j).is_ok_and(|j| rows[i].binary_search(&j).is_ok()),
        }
    }

    /// The members of row `i` in ASCENDING id order (the accessors'
    /// output-order contract). Returns a `Vec` rather than an iterator
    /// so both enum arms stay trivial; sparse rows are tiny, and the
    /// dense arm's accessors already paid an O(n) scan per call.
    fn row_ascending(&self, i: usize) -> Vec<usize> {
        match self {
            Self::Dense(rows) => rows[i].ones().collect(),
            Self::Sparse(rows) => rows[i].iter().map(|&j| j as usize).collect(),
        }
    }

    /// Forget `classes[i] ⊑ classes[j]` (test hook only, see [`apply_test_cuts`]).
    fn remove(&mut self, i: usize, j: usize) {
        match self {
            Self::Dense(rows) => rows[i].set(j, false),
            Self::Sparse(rows) => {
                if let Ok(j) = u32::try_from(j)
                    && let Ok(pos) = rows[i].binary_search(&j)
                {
                    rows[i].remove(pos);
                }
            }
        }
    }

    fn len(&self) -> usize {
        match self {
            Self::Dense(rows) => rows.len(),
            Self::Sparse(rows) => rows.len(),
        }
    }

    /// #448: close the recorded relation transitively; returns the number of pairs
    /// added. Every recorded pair is a sound entailment, so every added one is too.
    ///
    /// A cut probe (or a trusted wedge `Sat`) records `(a, c)` as "not subsumed" while
    /// `(a, b)` and `(b, c)` are recorded; `is_subclass` then denies what
    /// `direct_subsumers` implies. One pass over the strongly connected components
    /// (iterative Tarjan), which come out supers-first: each component's closed row is
    /// its members plus the closed rows of its successor components, taken nearest
    /// first and skipped when already covered, so only the direct ones are merged in.
    ///
    /// UNSAT rows stay elided (empty). A satisfiable row can still hold an unsat
    /// column: the top-down driver's closure seed keeps a told unsat super of a class
    /// whose own unsat probe was cut (`RUSTDL_MAX_NODES`, a deadline). Such a "stray"
    /// column is no node of the component graph (its row is empty, it has no
    /// members); it is carried into its row's closed row instead, so predecessors
    /// inherit it (`p ⊑ a ⊑ u` gives `p ⊑ u`, sound) and the subset invariant below
    /// holds. Collected once here, so a matrix without strays pays nothing for them.
    fn close_transitively(&mut self, unsat: &HashSet<usize>) -> usize {
        let n = self.len();
        let to_u32 = |j: usize| u32::try_from(j).expect("class index fits in u32");
        // A bit test, not a hash lookup, on every recorded pair.
        let mut unsat_bits = FixedBitSet::with_capacity(n);
        for &u in unsat {
            unsat_bits.insert(u);
        }
        let mut strays: HashMap<u32, Vec<u32>> = HashMap::new();
        let mut succ: Vec<Vec<u32>> = Vec::with_capacity(n);
        for i in 0..n {
            let mut row: Vec<u32> = Vec::new();
            if !unsat_bits.contains(i) {
                let mut push = |j: usize| {
                    if j == i {
                        return;
                    }
                    if unsat_bits.contains(j) {
                        strays.entry(to_u32(i)).or_default().push(to_u32(j));
                    } else {
                        row.push(to_u32(j));
                    }
                };
                match self {
                    Self::Dense(rows) => rows[i].ones().for_each(&mut push),
                    Self::Sparse(rows) => rows[i].iter().for_each(|&j| push(j as usize)),
                }
            }
            succ.push(row);
        }
        let comp = tarjan_components(&succ);
        let ncomp = comp.iter().map(|&c| c as usize + 1).max().unwrap_or(0);
        let mut members: Vec<Vec<u32>> = vec![Vec::new(); ncomp];
        for (i, &c) in comp.iter().enumerate() {
            if !unsat.contains(&i) {
                members[c as usize].push(to_u32(i));
            }
        }
        // One scratch accumulator for every component (cleared per component, never
        // reallocated): a fresh n-bit set per component was most of a no-op pass's cost.
        // The sparse arm clears only the bits it set, so it stays O(row) per component.
        let mut acc = FixedBitSet::with_capacity(n);
        let mut touched: Vec<u32> = Vec::new();
        let mut added = 0usize;
        for (c, mem) in members.iter().enumerate() {
            if mem.is_empty() {
                continue;
            }
            // Successor components, nearest first: Tarjan finishes a component after
            // every component it reaches, so a higher id is closer to `c`.
            let mut nexts: Vec<u32> = mem
                .iter()
                .flat_map(|&m| succ[m as usize].iter().map(|&k| comp[k as usize]))
                .filter(|&d| d as usize != c)
                .collect();
            nexts.sort_unstable_by(|a, b| b.cmp(a));
            nexts.dedup();
            let rep_of = |d: u32| members[d as usize][0] as usize;
            // `acc` ends as the closed row of `c`, and every member's recorded row is a
            // SUBSET of it: each recorded satisfiable super lies in `c` (seeded below)
            // or in a successor component, which is either merged or covered by a
            // nearer successor's row, already closed (ids are completion-ordered), and
            // each stray is added after the successors. So merging `acc` into a row
            // equals overwriting the row with it, and the bits it adds are exactly
            // `|acc| - |row|`. (The coverage skip stays valid: a stray is unsat, never a
            // component's representative.)
            let member_strays = || mem.iter().filter_map(|m| strays.get(m)).flatten().copied();
            match self {
                Self::Dense(rows) => {
                    acc.clear();
                    for &m in mem {
                        acc.insert(m as usize);
                    }
                    for &d in &nexts {
                        let r = rep_of(d);
                        if !acc.contains(r) {
                            acc.union_with(&rows[r]);
                        }
                    }
                    for u in member_strays() {
                        acc.insert(u as usize);
                    }
                    // One word-level pass per member, writing only the words that change
                    // (a no-op pass then only reads the row).
                    for &m in mem {
                        for (w, &a) in rows[m as usize]
                            .as_mut_slice()
                            .iter_mut()
                            .zip(acc.as_slice())
                        {
                            let new = a & !*w;
                            if new != 0 {
                                added += new.count_ones() as usize;
                                *w |= new;
                            }
                        }
                    }
                }
                Self::Sparse(rows) => {
                    touched.clear();
                    for &m in mem {
                        if !acc.put(m as usize) {
                            touched.push(m);
                        }
                    }
                    for &d in &nexts {
                        let r = rep_of(d);
                        if !acc.contains(r) {
                            for &j in &rows[r] {
                                if !acc.put(j as usize) {
                                    touched.push(j);
                                }
                            }
                        }
                    }
                    for u in member_strays() {
                        if !acc.put(u as usize) {
                            touched.push(u);
                        }
                    }
                    for &j in &touched {
                        acc.set(j as usize, false);
                    }
                    touched.sort_unstable();
                    for &m in mem {
                        let row = &mut rows[m as usize];
                        debug_assert!(
                            row.iter().all(|j| touched.binary_search(j).is_ok()),
                            "#448 subset invariant: row {m} is not a subset of its closed row"
                        );
                        if row.len() != touched.len() {
                            added += touched.len() - row.len();
                            row.clone_from(&touched);
                        }
                    }
                }
            }
        }
        added
    }
}

/// Strongly connected components of `succ`, as a component id per node. Ids are
/// assigned in completion order, so every component reachable from `c` has an id
/// below `c`'s (iterative Tarjan: no recursion depth limit on deep hierarchies).
fn tarjan_components(succ: &[Vec<u32>]) -> Vec<u32> {
    const UNSEEN: u32 = u32::MAX;
    let n = succ.len();
    let mut index = vec![UNSEEN; n];
    let mut low = vec![0u32; n];
    let mut on_stack = vec![false; n];
    let mut comp = vec![UNSEEN; n];
    let mut stack: Vec<u32> = Vec::new();
    let mut next_index = 0u32;
    let mut next_comp = 0u32;
    // Explicit DFS frames: (node, position in its successor list).
    let mut frames: Vec<(u32, usize)> = Vec::new();
    for root in 0..n {
        if index[root] != UNSEEN {
            continue;
        }
        let root = u32::try_from(root).expect("class index fits in u32");
        frames.push((root, 0));
        index[root as usize] = next_index;
        low[root as usize] = next_index;
        next_index += 1;
        stack.push(root);
        on_stack[root as usize] = true;
        while let Some(&(v, pos)) = frames.last() {
            let vu = v as usize;
            if pos < succ[vu].len() {
                let w = succ[vu][pos];
                if let Some(top) = frames.last_mut() {
                    top.1 += 1;
                }
                let wu = w as usize;
                if index[wu] == UNSEEN {
                    index[wu] = next_index;
                    low[wu] = next_index;
                    next_index += 1;
                    stack.push(w);
                    on_stack[wu] = true;
                    frames.push((w, 0));
                } else if on_stack[wu] {
                    low[vu] = low[vu].min(index[wu]);
                }
            } else {
                frames.pop();
                if let Some(&(parent, _)) = frames.last() {
                    let pu = parent as usize;
                    low[pu] = low[pu].min(low[vu]);
                }
                if low[vu] == index[vu] {
                    while let Some(w) = stack.pop() {
                        on_stack[w as usize] = false;
                        comp[w as usize] = next_comp;
                        if w == v {
                            break;
                        }
                    }
                    next_comp += 1;
                }
            }
        }
    }
    comp
}

/// Test-only hook (`RUSTDL_CLASSIFY_TEST_CUT_PAIRS`, not a user knob; precedent
/// `RUSTDL_CLASSIFY_DENSE_MAX`): `"<sub> <sup>;<sub> <sup>"` makes each named pair a
/// deterministic cut, as if its probe had hit the deadline: the pair is dropped from
/// the matrix and recorded in `timed_out_pair_ids`. #448's closure tests need a cut
/// that does not depend on timing. Applied at matrix assembly, so it covers the n²
/// and top-down drivers alike. Unknown IRIs, reflexive pairs and unsat subjects are
/// ignored.
fn apply_test_cuts(
    entailed: &mut EntailmentMatrix,
    stats: &mut ClassificationStats,
    iris: &[String],
    unsat: &HashSet<usize>,
) {
    let Ok(spec) = std::env::var("RUSTDL_CLASSIFY_TEST_CUT_PAIRS") else {
        return;
    };
    let pos = |iri: &str| iris.iter().position(|c| c == iri);
    for pair in spec.split(';') {
        let mut it = pair.split_whitespace();
        let (Some(a), Some(b)) = (it.next(), it.next()) else {
            continue;
        };
        let (Some(i), Some(j)) = (pos(a), pos(b)) else {
            continue;
        };
        if i == j || unsat.contains(&i) {
            continue;
        }
        entailed.remove(i, j);
        stats.timed_out_pairs += 1;
        stats.timed_out_pair_ids.push((
            u32::try_from(i).expect("class index fits in u32"),
            u32::try_from(j).expect("class index fits in u32"),
        ));
    }
}

/// Result of [`classify`]. Holds the complete pairwise subsumption
/// matrix over every declared named class plus the IRIs themselves,
/// keyed by stable insertion order.
#[derive(Debug, Clone)]
pub struct Classification {
    classes: Vec<String>,
    index: HashMap<String, usize>,
    /// Row `i` holds the SATISFIABLE supers of `classes[i]` (including
    /// the reflexive entry `i` for satisfiable classes); rows of
    /// unsatisfiable classes are elided. Read ONLY through
    /// [`Self::entails`] — never touch a raw row (see the invariant
    /// there).
    entailed: EntailmentMatrix,
    unsatisfiable_idxs: HashSet<usize>,
    stats: ClassificationStats,
    /// Memoized transitive reduction, built on first use iff
    /// [`fast_direct_subsumers_enabled`]. Derived purely from the three fields
    /// above, so cloning an empty cell (or a filled one) is always consistent.
    direct_index: std::sync::OnceLock<DirectSubsumerIndex>,
    /// #688: `direct_subsumers_fast` may skip a super already covered by another
    /// ([`DirectSubsumerIndex::directs_of`]). True only when BOTH the satisfiable
    /// rows are known to be transitive AND `RUSTDL_FAST_DIRECT_SKIP` was on when
    /// that was established ([`Classification::mark_rows_transitive`]: after
    /// [`Classification::close_matrix`] ran, or on a complete saturation
    /// fixpoint). Defaults to `false`, so a constructor that forgets it gets the
    /// exact pre-#688 algorithm. Decided at construction, not read from the env
    /// when the lazy index is built.
    skip_covered_supers: bool,
}

/// The expressivity fragment of an ontology, used to surface
/// whether `trust_sat` is sound by construction (EL+) or only
/// empirically (`Horn` and the rest; see #124, #568). See
/// `docs/fragment-completeness.md` for the precise contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FragmentClassification {
    /// Pure EL+ fragment (Kazakov ELK-style). Saturator alone is
    /// complete. `trust_sat` is sound by construction.
    PureEl,
    /// Horn DL-clauses (every clausified axiom has ≤ 1 head atom and the
    /// clausifier handles every axiom).
    ///
    /// **This is a clause-shape observation, NOT a completeness claim** (#124).
    /// It once asserted "the hyper Horn fixpoint is complete by construction",
    /// and `completeness_guaranteed()` spent that claim — but the shortcircuit
    /// runs the EL saturator rather than the hyper fixpoint, and on a Horn
    /// ontology `classify` can miss a subsumption both peer oracles derive
    /// (`X ⊑ ∃r.B`, `Domain(r, ∃s.Z)`, `∃s.Z ⊑ W` ⟹ `X ⊑ W`). Kept as a
    /// diagnostic label because the shape is still worth reporting; it no longer
    /// certifies anything.
    Horn,
    /// The ontology uses disjunctive heads, axioms the clausifier
    /// defers, or other constructs outside the provably-complete
    /// fragment. `trust_sat` is sound by composition (empirically
    /// across the measured corpus) but not formally proven.
    #[default]
    OutOfFragment,
}

impl std::fmt::Display for FragmentClassification {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PureEl => f.write_str(
                "pure-EL (trust_sat sound by construction; saturator alone is complete)",
            ),
            Self::Horn => f.write_str(
                "Horn clause shape (NOT a completeness claim — see #124; \
                 trust_sat is empirically sound here, not proven complete)",
            ),
            Self::OutOfFragment => {
                f.write_str("out-of-EL (trust_sat empirically sound; see fragment-completeness.md)")
            }
        }
    }
}

/// Classify the expressivity fragment of an ontology. `PureEl` means
/// the saturator is complete on this input. `Horn` means the
/// clausified form has only Horn clauses (≤ 1 head atom) and no
/// deferred axioms — a clause-shape label, NOT a completeness claim
/// (#124): the wedge's trusted `Sat` can miss there too (#564, #568).
/// Anything else is `OutOfFragment` — the engine remains
/// empirically sound across the measured corpus, but no formal proof
/// of completeness covers it.
///
/// Cost note: when the ontology is not pure-EL this runs the
/// clausifier once to inspect the clause shape histogram
/// (`ClauseStats`). One-shot per `analyze_fragment` call (called once
/// per classify), startup-time only, not in the hot loop.
#[must_use]
pub fn analyze_fragment(internal: &InternalOntology) -> FragmentClassification {
    if is_pure_el(internal) {
        return FragmentClassification::PureEl;
    }
    let (_clauses, stats) = owl_dl_core::clause::clausify_with_stats(internal);
    // #613: an ontology with a complex-disjointness fallback site is Horn only on
    // the full clause set, and a caller that did not fix the mode (justify's oracle,
    // a two-tier classify's caller) may get answers from the weaker one, where those
    // axioms are deferred. Only the full tier (`Some(true)`) may read Horn.
    if stats.complex_disjoint_sites > 0 && internal.complex_disjoint != Some(true) {
        return FragmentClassification::OutOfFragment;
    }
    if stats.disjunctive == 0 && stats.deferred == 0 {
        return FragmentClassification::Horn;
    }
    FragmentClassification::OutOfFragment
}

/// #568: which engine decided a class in the top-down driver's unsat probe.
#[derive(Debug, Clone, Copy)]
enum ProbeBy {
    /// The EL saturator's closure (`C ⊑ ⊥`).
    Saturation,
    /// The label cache's wedge `Unsat`: sound in any fragment.
    WedgeUnsat,
    /// The label cache's wedge `Sat`: trusted, not verified.
    WedgeSat,
    /// A row `RUSTDL_SKIP_PROVEN_SEARCHES` certified: satisfiable, and no wedge ran.
    ProvenRow,
    /// An element of the model of `RUSTDL_SHARED_MODEL`: satisfiable, checked.
    SharedModel,
    /// The main tableau (including a cut probe).
    Tableau,
}

/// Per-call instrumentation: who decided what during the pairwise
/// classification loop. Useful for understanding when the EL
/// saturation oracle is pulling its weight versus when the tableau
/// is doing the work.
// `struct_excessive_bools`: this is an instrumentation record, not an API taking
// boolean parameters — each flag is an independently-read diagnostic, and grouping
// them into an enum would make every consumer match on unrelated dimensions.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Default)]
pub struct ClassificationStats {
    /// `RUSTDL_SAT_INVERSE`: a bound stopped the saturation's search through inverse roles.
    /// What it derived is entailed; more might have been. Always false with the flag off.
    pub saturation_inverse_cut: bool,
    /// The same, for a deadline. Part of `incomplete`.
    pub saturation_inverse_late: bool,
    /// Whether the gated classify consistency probe was ADMITTED (its layers
    /// actually ran) on this call. Diagnostic, and load-bearing for testing:
    /// admission is what `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE` changes, and on a
    /// CONSISTENT ontology admission has no effect on the verdict — so a test that
    /// asserts on `inconsistent` cannot distinguish "the probe ran and found nothing"
    /// from "the probe never ran". Two sabotages of an earlier verdict-only canary
    /// both passed for exactly that reason.
    pub consistency_probe_admitted: bool,
    /// #446: the consistency probe ([`probe_says_inconsistent`]) was admitted and
    /// reached no verdict: its wedge layer did not decide and its bounded `⊤` probe
    /// (layer 3) was cut by its budget, the node cap or the depth limit. Each
    /// admitted call sets it to that call's outcome, so a later verdict replaces an
    /// earlier give-up. The classify drivers fold it into
    /// `consistency_undetermined`, whatever `RUSTDL_CLASSIFY_INCONSISTENCY` says:
    /// the probe has its own switch (`RUSTDL_CLASSIFY_CONSISTENCY_PROBE`) and only
    /// reports when it ran. Diagnostic and for tests, like
    /// `consistency_probe_admitted`; not in `classify --json`.
    pub consistency_probe_gave_up: bool,
    /// The inconsistency pre-check reached no verdict: a route gave up (wedge
    /// `Stalled`, or an `ABox`-saturation timeout with no wedge model) or was
    /// skipped because the global deadline had already passed (#162), or the
    /// consistency probe was admitted and gave up (#446,
    /// `consistency_probe_gave_up`). So `inconsistent == false` is "no clash found", not a proof. On
    /// a KB that really is inconsistent every class is unsatisfiable, so the
    /// hierarchy may be missing entailments; `completeness_guaranteed()` is then
    /// false, and `classify --json` reports it as `consistency_undetermined`
    /// (#204 review: a pigeonhole over `TBox`-only individuals read
    /// `consistent: true, incomplete: false`). #539: `classify_saturation_only`
    /// sets it whenever the input is not `PureEl` and the closure found no clash,
    /// since nothing but the closure looked for one.
    pub consistency_undetermined: bool,
    /// #429: "consistent" rests on a consistency-wedge `Sat` that no main-tableau
    /// run verified: the pre-check's wedge route, or the consistency probe's
    /// wedge layer, decided it (the probe's main-tableau layer finding a model
    /// clears it, unless `data_case_split_risk` is set and the ontology has individuals:
    /// that model does not split data values by cases either, #918). The wedge is not proven complete (it missed clashes in #290 and
    /// #376), so if that `Sat` is wrong the KB is inconsistent and every class is
    /// unsatisfiable. A trust decision, not a give-up: separate from
    /// `consistency_undetermined` (a route gave up) and from
    /// `trusted_sat_refutations` (per pair). Never set when `inconsistent`. It can
    /// stand beside `consistency_undetermined` after a conversion cut (a wedge
    /// `Sat` on the partial KB), or when the pre-check's wedge said `Sat` and the
    /// consistency probe, admitted later, then gave up (#446). The #392/#401 name
    /// for the same fact.
    pub relies_on_trusted_consistency: bool,
    /// #558: when [`Self::relies_on_trusted_consistency`], the clauses the
    /// CONSISTENCY wedge's matcher refuses (they never fire), so its `Sat` is a model
    /// of a weaker KB. A different wedge from [`Self::wedge_clauses_refused`]
    /// (classify's own, condition 4 of the guarantee): this one also clausifies the
    /// `ABox`. 0 when consistency does not rest on that wedge, and (as on
    /// `consistent`) with `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED=0`.
    pub consistency_wedge_clauses_refused: usize,
    /// #558: as [`Self::consistency_wedge_clauses_refused`], for that wedge
    /// clausifier's deferral events (encodings it skipped; one axiom can count more
    /// than once). Masked by trust the same way; not by the report flag (see
    /// `QueryStats::wedge_clauses_deferred`). 0 is not proof the wedge saw the whole KB.
    pub consistency_wedge_clauses_deferred: usize,
    /// #214: the wedge decided pairs with Layer A OFF (`RUSTDL_CLASSIFY_ROLE_HIERARCHY=0`,
    /// or above `layer_a_affordable`'s cap) on an ontology whose role hierarchy is
    /// non-trivial. Its exact-id role matching cannot see sub-role, inverse or
    /// symmetric reasoning, and its trusted `Sat` can then miss an entailment
    /// silently, so completeness is not guaranteed: [`Classification::
    /// completeness_guaranteed`] is false and `classify --json` reports this
    /// field (`RUSTDL_REPORT_WEDGE_HIERARCHY_BLIND`). It does NOT set
    /// `incomplete`, which means only that a class pair or probe was cut (#574).
    pub wedge_hierarchy_blind: bool,
    /// #722 stage 3b: distinct check-time string-language products the budget
    /// (`RUSTDL_STRING_CHECK_WORK`) cut during the run (the per-node conjunction check and
    /// `card_sat`'s string bucket), each a clash that may have been missed. Voids
    /// [`Classification::completeness_guaranteed`]; it does NOT set `incomplete` (#574).
    pub string_check_incomplete: u64,
    /// #533: classify trusted at least one wedge model that may not be a model of the
    /// full `KB`: it touches a nominal while some `ABox` fact did not apply in it (not
    /// given to the classify wedge, i.e. outside the nominal reach or an
    /// object-property assertion while `RUSTDL_CLASSIFY_NOMINAL_OPA` is off; or given
    /// for an individual the model does not instantiate). Such a model can hide a real
    /// subsumption or an unsatisfiable class, so [`Classification::
    /// completeness_guaranteed`] is false and `classify --json` reports this field
    /// (`RUSTDL_REPORT_WEDGE_ABOX_BLIND`). A model with no nominal-labelled node is
    /// not counted: it can be united disjointly with any model of the full `KB`. It
    /// does NOT set `incomplete`, which means only that a class pair or probe was cut
    /// (#574). With `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` such models are demoted
    /// instead (`wedge_abox_demoted`) and this stays false. Near-universal on input with
    /// both a nominal and an `ABox`: set on 353 of the 374 consistent ORE ontologies of
    /// that kind that finish at 60 s (2026-11-26), all of which already had
    /// `completeness_guaranteed()` false.
    pub wedge_abox_blind: bool,
    /// #533: the `ABox`-blind wedge models behind `wedge_abox_blind` (per-class
    /// label models kept, plus per-pair `NotSubsumed` verdicts trusted). Recorded
    /// whatever `RUSTDL_REPORT_WEDGE_ABOX_BLIND` says. Diagnostic.
    pub wedge_abox_blind_models: u64,
    /// #533: `ABox`-blind wedge models demoted under
    /// `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` (a label `Sat` turned into no verdict,
    /// a per-pair `NotSubsumed` sent to the main tableau). 0 with the flag off.
    pub wedge_abox_demoted: u64,
    /// #608: some classify probe did not instantiate an individual named in a `TBox`
    /// nominal (`{b}`, `ObjectHasValue(S b)`) whose omission no other signal reports.
    /// The main tableau leaves out one with no `ABox` axiom; the wedge, which
    /// instantiates no individual on its own, also leaves out one the `ABox` names
    /// only in `DifferentIndividuals` (an individual with a fact is #533's
    /// `wedge_abox_blind`). Such an individual exists in every model, so what the
    /// `TBox` says about it (`{b} ⊑ ∃S.{a}`) constrains every class whose model
    /// reaches `{a}`; a probe that never instantiates it can miss a subsumption or an
    /// unsatisfiable class that `subclass` (seeded since #356) finds.
    /// [`Classification::completeness_guaranteed`] is false when this is set. It does
    /// NOT set `incomplete`, which means only that a class pair or probe was cut
    /// (#574). `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS=1` seeds them and clears it, unless
    /// the wedge's nominal semantics are off (`RUSTDL_CLASSIFY_WEDGE_NOMINALS=0`).
    /// False on input with no such individual. Set on 56 of the 406 ORE ontologies
    /// with a nominal that classify finishes at 60 s (2026-11-27).
    pub tbox_individuals_unseeded: bool,
    /// #608: how many individuals [`Self::tbox_individuals_unseeded`] counts (over
    /// both probes). Diagnostic; may include an individual some probe reaches anyway
    /// through the class under test.
    pub tbox_individuals_unseeded_count: u64,
    /// #353: clauses the wedge's matcher refuses (a body it cannot match even
    /// after the clausifier splits over-cap bodies into named branches). A refused
    /// clause never fires, so the wedge's trusted `Sat` can miss an entailment
    /// silently: [`Classification::completeness_guaranteed`] is false when this is
    /// non-zero, and `classify --json` reports it
    /// (`RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED`). It does NOT set `incomplete`, which
    /// means only that a class pair or probe was cut (#574). 0 when there is no wedge.
    pub wedge_clauses_refused: usize,
    /// #600: the classify wedge clausifier's deferral events: encodings of the
    /// input's axioms it skipped, so the wedge never sees them and its trusted `Sat`
    /// can miss what they entail (one axiom can count more than once). At the default
    /// this counts complex `DisjointClasses` / `DisjointUnion` members (#600; the
    /// opt-in `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT=1` encodes them up to
    /// `TRIGGERLESS_FALLBACK_CAP` trigger-less ones); what we observed deferred on ORE
    /// otherwise is the antecedent DNF cap (the reflexive-derived cap can also
    /// defer). Reported only:
    /// the guarantee needs `PureEl`, which answers from the saturator without a wedge.
    /// 0 when there is no wedge.
    pub wedge_clauses_deferred: usize,
    /// #613: class pairs and per-class probes whose verdict rests on the clause set
    /// WITHOUT #600's complex-disjointness fallback, because the run with it was cut
    /// (its own budget, `RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`, the global deadline, or a
    /// per-pair cut). Those verdicts are main's (the weaker clause set's trusted
    /// `Sat`), so a subsumption, an unsatisfiable class or an inconsistency that only
    /// the fallback reveals can be missing. At least 1 when that run did not finish
    /// or was skipped (budget 0). 0 when the ontology has no fallback site, the full
    /// run finished, or the flag is off (`RUSTDL_CLAUSIFY_COMPLEX_DISJOINT=0`, where
    /// `wedge_clauses_deferred` carries the signal). It does NOT set `incomplete`: no
    /// pair took a default beyond what the weaker run reports. 0 does not mean every
    /// complex member was verified: past `TRIGGERLESS_FALLBACK_CAP` the full tier
    /// defers the rest too, and `wedge_clauses_deferred` counts them.
    pub complex_disjoint_unverified: usize,
    /// #354: individual equalities the KB forces that classify found and gave the
    /// classify wedge (`RUSTDL_CLASSIFY_DERIVED_SAME`).
    pub derived_same: usize,
    /// #354: candidate individual equalities classify did not decide (a probe was cut
    /// by its budget or the global deadline, or the probe cap was reached). Each is an
    /// equality classify may be missing, as it always did before #354, so
    /// [`Classification::completeness_guaranteed`] is false when this is non-zero and
    /// `classify --json` reports it. It does NOT set `incomplete`, which means only that
    /// a class pair or per-class unsat probe was cut (#574); an equality probe is neither.
    pub derived_same_undecided: usize,
    /// #354: candidate pairs considered and probes run (cost telemetry).
    pub derived_same_candidates: usize,
    /// See [`ClassificationStats::derived_same_candidates`].
    pub derived_same_probes: usize,
    /// Axioms dropped during conversion, tallied by diagnostic kind (issue
    /// #43). Carried here so a caller that wants the tally does NOT have to
    /// re-run `convert_ontology` to get it: the CLI used to, which cost a
    /// SECOND full conversion per invocation. That was invisible while
    /// reasoning dominated, but on a conversion-bound ontology it doubles the
    /// wall — `ore_ont_868` spends 42 s of a 92 s classify converting, twice.
    /// Stamped by the two internal classify entry points, so no result path
    /// can forget it.
    pub dropped: owl_dl_core::DroppedAxioms,
    /// #543: the ontology uses a universal role (`owl:topObjectProperty`, a role above
    /// it, or `owl:topDataProperty` outside the super-property position) where its
    /// universal-role semantics could change a class-level entailment. rustdl treats it
    /// as an ordinary property, which is sound for positives, so a negative answer or a
    /// missing entailment may be wrong. See
    /// `owl_dl_core::top_bottom_roles::universal_role_ordinary`. Stamped next to
    /// `dropped`. Condition 9 of [`Self::completeness_guaranteed`]; a proved
    /// inconsistency masks it (every entailment then holds).
    pub universal_role_ordinary: bool,
    /// #692: source axioms that restrict a non-simple role outside OWL 2 DL
    /// (`owl_dl_core::ontology::InternalOntology::nonsimple_out_of_profile`). The
    /// saturator does not merge on such a functional role, and with
    /// `RUSTDL_NONSIMPLE_DROP=1` they are dropped, so the answer may miss entailments:
    /// non-zero voids [`Self::completeness_guaranteed`], even with nothing in `dropped`.
    pub nonsimple_out_of_profile: usize,
    /// #589: some data key may need reasoning by cases that no engine does
    /// ([`owl_dl_core::convert::data_case_split_risk`]): a data range that is not a
    /// single value meets another of the same value space without a seeded `⊑` into
    /// it, so an entailment that needs the value-level split (`∃d.{1,2}` with
    /// `hasValue(d,1) ⊑ E` and `hasValue(d,2) ⊑ E`) can be missed. Stamped next to
    /// `dropped`. Condition 12 of [`Self::completeness_guaranteed`]; a proved
    /// inconsistency masks it.
    pub data_case_split_risk: bool,
    /// #538: n-ary axioms whose repeated operands conversion collapsed (their operands
    /// are a set; `owl_dl_core::set_operands`). Not a give-up and not in `dropped`: under
    /// the set reading nothing is lost. Under a list reading each could add positives
    /// (`DisjointClasses(C C)` would make `C` unsat), which is why it is reported.
    /// Stamped next to `dropped`.
    pub collapsed_operands: owl_dl_core::CollapsedOperands,
    /// Pairwise subsumption queries answered `yes` by saturation's
    /// EL closure (no tableau call issued).
    pub saturation_subsumption_hits: usize,
    /// Pairwise subsumption queries that the saturation closure did
    /// not witness, dispatched to the tableau.
    pub tableau_subsumption_calls: usize,
    /// Bound-the-tail (`RUSTDL_BOUND_DIVERGED_TAIL`): pairs whose main-tableau
    /// fallthrough was skipped because the wedge diverged (thrashed at saturated
    /// depth). Also counted in `timed_out_pairs`. Diagnostic only.
    pub diverged_tail_skips: usize,
    /// Phase 0 bound-the-tail exploration (diagnostic): a "stall fallthrough" is
    /// a wedge `Unknown`/`UnknownDiverged` (a stall, not a fast-refute/counting
    /// verify) that reached the main tableau. The rescue rate
    /// `fallthrough_subsumed / fallthrough_ran` decides whether skipping the
    /// fallthrough is MISSED-safe; the `_diverged` splits say whether rescues
    /// come from divergence- vs deadline-stalls.
    /// #139: stall fallthroughs skipped by `RUSTDL_BOUND_STALL_TAIL`. Non-vacuity
    /// signal — 0 with the flag ON means the skip never fired.
    ///
    /// MUST be added to BOTH worker-stat merge sites below. It was not, on first
    /// write, so it read 0 after firing 69 892 times — a vacuous non-vacuity signal,
    /// which is the exact failure it exists to prevent. The merges are hand-maintained
    /// field lists; adding a counter without adding it there is silent.
    pub stall_tail_skips: usize,
    /// #288: of `timed_out_pairs`, the main-tableau probes (per-class unsat
    /// probes and pair probes) that were cut by the search's decision-depth
    /// limit (`MAX_SEARCH_DEPTH`), directly or through early-abandon, rather
    /// than by a deadline or the node cap. No per-pair timeout recovers these:
    /// only the deadline-free search, whose limit (`DEEP_SEARCH_DEPTH`) is far
    /// larger, can. With the opt-in `RUSTDL_TABLEAU_ITERATIVE_DEEPENING`, the
    /// limit is the schedule's last level rather than 256. The CLI
    /// banner and the Python warning report them separately so they are not
    /// described as timeouts.
    ///
    /// MUST be added to BOTH worker-stat merge sites (see `stall_tail_skips`).
    pub depth_capped_pairs: usize,
    /// #462/#475: main-tableau probes (per-class unsat probes and pair probes) that ended
    /// in `NoVerdict` as an internal limit, likely a reasoner bug (#449), not a budget cut:
    /// a **deadline-free** probe (it searches to `DEEP_SEARCH_DEPTH`), or any probe whose
    /// deterministic saturation **stalled** (`crate::last_probe_stalled`), budgeted or
    /// not. Each is also a `timed_out_pairs` entry with an undecided marker (whatever
    /// `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE` says), and the probe takes its sound default,
    /// but it is **not** counted in `depth_capped_pairs`. A `NoVerdict` on a BUDGETED probe
    /// that did not stall is the routine depth-cap cut (#288) and is not counted here.
    /// `classify --json` reports it as `no_verdict_pairs`; the CLI prints the #449 note
    /// and exits 3 when it is non-zero.
    ///
    /// MUST be added to BOTH worker-stat merge sites (see `stall_tail_skips`). The
    /// label-sweep site (`fold_probe_stats`) always sees 0 today, because the sweeps are
    /// always budgeted; it is there for a future deadline-free sweep, and no test can
    /// pin it until one exists.
    pub no_verdict_pairs: usize,
    pub fallthrough_ran: usize,
    pub fallthrough_subsumed: usize,
    pub fallthrough_notsubsumed: usize,
    pub fallthrough_noverdict: usize,
    pub fallthrough_from_diverged: usize,
    pub fallthrough_subsumed_diverged: usize,
    /// Classes flagged as `⊑ ⊥` by saturation directly (no per-class
    /// tableau probe issued). #568: only the EL saturator; before, the top-down
    /// driver also counted the wedge label verdicts here (now
    /// `wedge_unsat_probe_hits` / `wedge_sat_probe_hits`).
    pub saturation_unsat_hits: usize,
    /// Classes that needed a per-class tableau satisfiability probe
    /// (saturation had no opinion).
    pub tableau_unsat_calls: usize,
    /// #568: classes the top-down driver's unsat probe found unsatisfiable from the
    /// label cache's wedge `Unsat` (sound in any fragment), without a tableau call.
    pub wedge_unsat_probe_hits: usize,
    /// #568: classes the top-down driver's unsat probe took as SATISFIABLE from the
    /// label cache's wedge `Sat`, without a tableau call. A trusted `Sat`: sound only
    /// where the wedge is complete, so it can hide an unsatisfiable class (the #564
    /// shape with `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0`). Part of the CLI's
    /// `trusted_sat_refutations`. With `saturation_unsat_hits`,
    /// `wedge_unsat_probe_hits`, `proven_row_sat_hits` and `tableau_unsat_calls` it sums to the class count
    /// on that driver.
    pub wedge_sat_probe_hits: usize,
    /// #661: with `RUSTDL_WEDGE_BLOCK_VALIDATE=1`, the classes (IRIs) whose
    /// satisfiability classify took from a label-cache wedge `Sat` the block check
    /// counted invalid or unvalidatable. Diagnostic only; empty with the flag off.
    pub wedge_block_flagged_sat_classes: Vec<String>,
    /// #896 (0 with `RUSTDL_WEDGE_DISTRUST_INVALID=0`): classes whose wedge
    /// label model was found not to be a model and was not used.
    pub wedge_invalid_classes: usize,
    /// #896: class pairs whose wedge countermodel was found not to be a model.
    pub wedge_invalid_pairs: usize,
    /// #896: of both, those the main tableau left undecided within its budgets. The
    /// result is then `incomplete`.
    pub wedge_invalid_undecided: usize,
    /// #896: of those, the ones the main tableau was not asked about, because such
    /// questions had used up the time or number they get. Also in `timed_out_pairs`.
    pub wedge_invalid_refused: usize,
    /// Flagged class answers tried again by the main tableau.
    pub wedge_rechecked: usize,
    /// Direct rechecks that established unsatisfiability, excluding classes inferred empty by propagation.
    pub wedge_changed: usize,
    /// Rechecks without a verdict. Each records an incomplete unsat probe.
    pub wedge_undecided: usize,
    /// True iff the entire ontology fits inside the EL fragment
    /// our saturation engine is complete for — in that case the
    /// tableau is never invoked and saturation's `no` answer is
    /// itself the verdict (`no` pairs aren't counted in
    /// `saturation_subsumption_hits`, only the `yes` pairs are).
    pub pure_el_mode: bool,
    /// When the classifier was configured with a per-pair timeout,
    /// the number of pairs that hit it before the tableau returned
    /// a verdict. Those pairs default to `not subsumed` in the
    /// entailment matrix — sound (never reports a false positive),
    /// but may under-report subsumption.
    pub timed_out_pairs: usize,
    /// Pairs the main tableau decided after the wedge ran out of time (#872).
    /// On such inputs the result can vary with timing. Diagnostic only.
    pub recovered_wedge_timeouts: usize,
    /// #466: how many of [`Self::timed_out_pairs`] are cut per-class unsat
    /// probes (`flag_cut_probes`): classes whose satisfiability was left
    /// undecided and defaulted to satisfiable. Not the `(c, c)` markers of
    /// [`Self::timed_out_pair_ids`], which the global-deadline bails also push for
    /// classes whose satisfiability was decided. An empty unsat set proves
    /// nothing about consistency while this is non-zero, so it admits the
    /// consistency probe ([`probe_says_inconsistent`]) on a `TBox`-only KB too.
    pub cut_unsat_probes: usize,
    /// The `(sub, sup)` pairs whose subsumption probe timed out (defaulted to
    /// "not subsumed"). Parallel to `timed_out_pairs` (the count); this is the
    /// *set*, used to verify the anytime calibration claim (every miss is a
    /// flagged-undecided pair). Populated at the same sites that bump
    /// `timed_out_pairs`.
    ///
    /// Indices are **report positions** — positions in
    /// [`Classification::classes`], which is what
    /// [`Classification::undecided_pairs`] indexes with them. They are NOT
    /// `owl_dl_core::ClassId` indices: the two spaces differ whenever a
    /// synthetic `DKey` id sits below a user class (see `ReportedClasses`).
    pub timed_out_pair_ids: Vec<(u32, u32)>,
    /// Subsumptions recovered by the defined-SUB sweep: a union-defined
    /// `C ≡ D₁ ⊔ … ⊔ Dₙ` ⊑ a primitive sup `X` where every `Dᵢ ⊑ X` holds
    /// in the EL closure (sound by construction). Added directly, no tableau.
    pub defined_sub_sweep_recovered: usize,
    /// #448 (`RUSTDL_CLASSIFY_CLOSE_MATRIX`): subsumptions added by closing the
    /// recorded relation transitively. Non-zero where a pair was recorded "not
    /// subsumed" (a cut, or a trusted wedge `Sat`) while a chain through it was
    /// recorded, or where an edge reversed between two singleton classes (#775) has
    /// consequences; every added pair follows from recorded, sound ones. Diagnostic.
    pub matrix_closure_added_pairs: usize,
    /// #564: classify-wedge fixpoints the merge-churn guard stopped
    /// (`RUSTDL_WEDGE_MERGE_CHURN_GUARD`): each built nodes only to merge them away
    /// while the NN guard refused their blockers, and returned `Stalled`, so its probe
    /// or pair went to the main tableau instead. Diagnostic: no answer was guessed
    /// and the stop itself cuts nothing, so it does NOT set `incomplete`; a fall-through the
    /// tableau could not finish shows up in the usual fields. Counts the classify
    /// wedge only, not the consistency wedge (whose `Stalled` sets
    /// `consistency_undetermined`).
    pub wedge_merge_churn_stops: u64,
    /// A wedge Sat followed an exhausted parent recheck allowance, a
    /// parent-guard timeout (even if replay completed), or a required
    /// replay where only one of fallback and replay reached Sat.
    /// This cut need not appear in the list of timed-out pair IDs.
    pub wedge_refire_cut: bool,
    /// #571: classify's consistency wedge (the pre-check's `ABox`-seeded wedge)
    /// returned `Stalled`. Diagnostic.
    pub consistency_wedge_stalled: bool,
    /// #571: that wedge's fixpoints the merge-churn guard stopped, the usual cause
    /// of its `Stalled` (none means it stalled on its deadline or another cap).
    /// Not in `wedge_merge_churn_stops`, which counts the classify wedge only.
    pub consistency_wedge_merge_churn_stops: u64,
    /// #571: the verdict of the main-tableau fallback that ran after a `Stalled`
    /// consistency wedge (`RUSTDL_CLASSIFY_STALLED_WEDGE_FALLBACK`), or `None` when
    /// it did not run. `GaveUp` leaves `consistency_undetermined` set.
    pub stalled_wedge_fallback: Option<crate::StalledWedgeFallback>,
    /// #448: wall time of the closure passes, in microseconds (a no-op pass on a
    /// transitive matrix is far below a millisecond). Diagnostic.
    pub matrix_closure_us: u64,
    /// #448: how many closure passes ran (0 when the flag is off). Diagnostic.
    pub matrix_closure_runs: usize,
    /// Subsumptions recovered by the label-cache back-fold (Task 3,
    /// `RUSTDL_CLASSIFY_BACKFOLD`): entailed defined-`∃` names
    /// (`LabelOracle::Sat::derived_sups`) that `HyperEngine::backfold_derived`
    /// proved over the branch-free, merge-enriched `sat(c)` graph. Added
    /// directly, no tableau — mirrors `defined_sub_sweep_recovered`. Zero
    /// unless the flag is on. See
    /// `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md`.
    pub backfold_recovered: usize,
    /// Pairs proved subsumed by the H4 hypertableau wedge (sound
    /// `Unsat`), skipping the tableau. Zero unless the wedge is
    /// enabled (`RUSTDL_HYPERTABLEAU`).
    pub hyper_proven_pairs: usize,
    /// HF5: pairs refuted (concluded *not* subsumed) by the hyper
    /// engine's `Sat` verdict, skipping the tableau. Zero unless both
    /// `RUSTDL_HYPERTABLEAU` and `RUSTDL_HYPERTABLEAU_TRUST_SAT` are
    /// enabled — `Sat`-trust is sound only on workloads where the
    /// engine is complete (corpus-validated; off-corpus risky).
    pub hyper_refuted_pairs: usize,
    /// Wedge returned `NotSubsumed` in < `hyper_trust_sat_min_ms()` and
    /// the verdict was therefore distrusted: the tableau was asked
    /// instead. Counts each fall-through, regardless of the tableau's
    /// answer. Zero when [`hyper_trust_sat_min_ms`] returns 0.
    pub hyper_refuted_fast_pairs: u64,
    /// Subset of `hyper_refuted_fast_pairs` where the tableau actually
    /// returned `Subsumed` — the entailment the wedge would have dropped
    /// as MISSED but the slow path recovered. Directly tracks Phase 1's
    /// completeness lever.
    pub hyper_refuted_fast_flipped_pairs: u64,
    /// Per-class label heuristic (Phase 7): pairs where the orchestrator
    /// skipped `subsumes_via_tableau` because D was absent from C's
    /// label cache (sound non-subsumption via counterexample-model).
    pub label_cache_pruned: usize,
    /// Per-class label heuristic: pairs where D was present in C's
    /// label cache and the orchestrator fell through to the existing
    /// per-pair verification (might be coincidence of model).
    pub label_cache_pass_through: usize,
    /// Per-class label heuristic: pairs where the cache was missing
    /// (`NoVerdict` or hyper disabled) and the orchestrator fell through.
    pub label_cache_misses: usize,
    /// #160: label-heuristic prunes that were VERIFIED with the tableau instead
    /// of trusted. Non-vacuity signal — if this is 0 with the flag on, the gate
    /// never fired and any "no change" result proves nothing.
    pub label_cache_prunes_verified: usize,
    /// `RUSTDL_SKIP_PROVEN_SEARCHES`: the classes (IRIs) whose wedge search was skipped
    /// because their saturation row is proved complete. Always empty with the flag off. Diagnostic only: it
    /// raises no completeness guarantee.
    pub proven_rows: Vec<String>,
    /// Classes of [`Self::proven_rows`] that the unsat probe took as satisfiable from
    /// their row. Counted apart from [`Self::wedge_sat_probe_hits`]: no wedge ran, so it
    /// is not a trusted `Sat`.
    pub proven_row_sat_hits: usize,
    /// Pairs refuted because the super is absent from the sub's proven row. Counted apart
    /// from [`Self::label_cache_pruned`], for the same reason.
    pub proven_row_pruned: usize,
    /// #896: pairs refuted because the super is absent from the main tableau's own model
    /// of the sub, taken in place of an invalid wedge one. Counted apart from
    /// [`Self::label_cache_pruned`]: no wedge `Sat` is trusted. Zero with
    /// `RUSTDL_WEDGE_DISTRUST_INVALID` off.
    pub tableau_model_pruned: usize,
    /// `RUSTDL_SHARED_MODEL`: what became of the shared model; `None` with the flag off.
    /// Diagnostic only: it raises no completeness guarantee.
    pub shared_model: Option<crate::shared_model::SharedModelStats>,
    /// Classes that the unsat probe took as satisfiable from the shared model. Counted
    /// apart from [`Self::wedge_sat_probe_hits`]: the model was checked, not trusted.
    pub shared_model_sat_hits: usize,
    /// Pairs refuted by the shared model. Counted apart from [`Self::label_cache_pruned`],
    /// for the same reason.
    pub shared_model_pruned: usize,
    /// Phase 1b snapshot cache: pairs where the snapshot-replay path
    /// was consulted (some verdict returned by `try_replay`, not `None`).
    /// Sum of `*_subsumed + *_not_subsumed + *_aborts + (replay stalls)`.
    pub snapshot_replay_used: usize,
    /// Phase 1b snapshot cache: replay returned `Subsumed` (¬sup
    /// clashed with snapshot — answer used directly).
    pub snapshot_replay_subsumed: usize,
    /// Phase 1b snapshot cache: replay returned `NotSubsumed` and
    /// the orchestrator trusted it (gated by `trust_sat`).
    pub snapshot_replay_not_subsumed: usize,
    /// Phase 1b snapshot cache: replay returned `BackPropAborted`
    /// (either structural Unsafe risk or runtime sentinel fired —
    /// orchestrator fell through to wedge/tableau).
    pub snapshot_replay_aborts: usize,
    /// Phase 1b snapshot cache: pairs where the cache wasn't consulted
    /// or returned no verdict — flag OFF, ontology Unsafe, snapshot
    /// build failed (Unsat/Stalled on `sub`). Orchestrator fell through.
    pub snapshot_cache_falls_through: usize,
    /// Phase 1b.5 recon: per-sub count of pairs reaching
    /// `subsumes_via_tableau`. Keyed by sub `ClassId` index. Used to
    /// derive the pairs-per-sub distribution that determines whether
    /// snapshot caching can amortize on a workload.
    ///
    /// Temporary instrumentation — will be removed or formalized
    /// depending on the recon outcome.
    pub pairs_per_sub: std::collections::HashMap<u32, u32>,
    /// Phase 1b.5 recon: cold-wedge per-call cost histogram, in
    /// milliseconds. Bucket boundaries: 0, 1, 2-4, 5-9, 10-19,
    /// 20-49, 50-99, 100-999, ≥1000. Reset per classify run.
    pub wedge_cost_histogram_ms: [u64; 9],
    /// The expressivity fragment of the input ontology. Diagnostic only:
    /// surfaces whether `trust_sat` is sound by construction (`PureEl`)
    /// or sound by composition (`OutOfFragment`). See
    /// `docs/fragment-completeness.md`.
    pub fragment: FragmentClassification,
    /// Phase 2a recon: cumulative wall time spent in the Phase 7
    /// label cache build (per-class wedge calls). Measured at the
    /// `(0..n).into_par_iter().map(...).collect()` block in
    /// `classify_top_down_internal`. Diagnostic only.
    pub label_cache_build_wall_ms: u64,
    /// Phase 2a recon: cumulative wall time spent building snapshots
    /// in `SnapshotCache::get_or_build_snapshot`. Sum over all subs that
    /// hit the snapshot-build path (cache misses; cache hits cost
    /// near-zero). Diagnostic only.
    pub snapshot_cache_build_wall_ms: u64,
    /// Phase 2a recon: cumulative wall time spent inside
    /// `replay_with_neg_sup` / `replay_with_neg_sup_full_rerun` calls.
    /// Sum over all pairs reaching `subsumes_via_tableau` with the
    /// snapshot path active. Diagnostic only.
    pub snapshot_replay_wall_ms: u64,
    /// Wall time in the TIER WALK proper — the `for tier in &tiers` loop of
    /// `classify_top_down_internal`, MEASURED DIRECTLY. Diagnostic only.
    ///
    /// **This used to be a residual** (`total − label_cache − snapshot_build −
    /// snapshot_replay`), which silently charged every unmeasured phase — the
    /// EL saturation, `from_internal`, the unsat probes, both sweeps, the
    /// entailment-matrix BFS — to the tier walk. On `ore_ont_1028` it reported
    /// `tier_walk = 7198 ms` for a tier walk that actually took 80 ms, and an
    /// earlier taxonomy of the DNF corpus was FALSIFIED because of it: the
    /// instrument pointed at the wrong phase and a whole bucket classification
    /// was built on the reading. Every phase now has its own line item and the
    /// leftover is named [`Self::unattributed_wall_ms`], so a residual can never
    /// masquerade as a phase again.
    pub tier_walk_wall_ms: u64,
    /// Wall time in `owl_dl_saturation::saturate` (the EL closure). Diagnostic only.
    pub saturate_wall_ms: u64,
    /// Wall time in the KB-level inconsistency pre-check plus, on the
    /// saturation fast path, the `abox_check` build+run. Diagnostic only.
    pub precheck_wall_ms: u64,
    /// Wall time in `PreparedOntology::from_internal` plus the `abox_verdict()`
    /// that first forces it. Diagnostic only.
    pub prepare_wall_ms: u64,
    /// Wall time in the per-class unsatisfiability probe loop. Diagnostic only.
    pub unsat_probe_wall_ms: u64,
    /// Wall time in the defined-sup sweep, the defined-SUB sweep and the
    /// label-cache back-fold, together. Diagnostic only.
    pub sweep_wall_ms: u64,
    /// Wall time building the entailment matrix (closure seed + transitive-closure
    /// BFS over `direct_supers`). Diagnostic only.
    pub matrix_wall_ms: u64,
    /// The NAMED leftover: total classify wall minus every phase line item above.
    /// Covers the class-IRI/index build, the fragment analysis, tier grouping and
    /// the `Classification` assembly.
    ///
    /// It exists so the components SUM to the wall without any one phase
    /// absorbing the difference. If this grows large, a phase is missing a timer
    /// — which is exactly the failure the old residual `tier_walk_wall_ms` hid.
    /// Pinned by `phase_components_sum_to_wall` in `crates/owl-dl-cli/tests`.
    ///
    /// NOTE `snapshot_cache_build_wall_ms` / `snapshot_replay_wall_ms` are NESTED
    /// sub-timers of the label-cache and tier-walk phases, so they are
    /// deliberately NOT part of this sum — subtracting them would double-count.
    pub unattributed_wall_ms: u64,
    /// Phase 3a recon: count of classes that the per-class
    /// `BackPropRisk::classify_class` variant would mark Safe.
    /// Diagnostic only; the ontology-wide classifier still gates
    /// the snapshot cache.
    pub per_class_safe_count: usize,
    /// Phase 3a recon: count of classes that the per-class classifier
    /// would mark Unsafe. Diagnostic only.
    pub per_class_unsafe_count: usize,
    /// `ABox` consistency check fired (and the verdict was
    /// `Inconsistent`). When true, every class is unsatisfiable; the
    /// classify result mirrors Konclude's behaviour on inconsistent
    /// input. See `docs/superpowers/specs/2026-06-04-abox-consistency-check-design.md`.
    pub inconsistent: bool,
    /// Phase 2: subsumption pairs recovered by counting-pair verification —
    /// a wedge `NotSubsumed` that the main-tableau `concrete_domain_clash`
    /// flipped to `Subsumed` because the pair was data-counting-relevant.
    pub counting_verified_pairs: usize,
    /// `RUSTDL_PREP_DEADLINE` fired: the global wall-clock budget expired during
    /// a PREPARATION phase (EL saturation or
    /// `PreparedOntology::from_internal`), so the reported hierarchy is the EL
    /// closure read-off — **sound, and a deliberate under-approximation**.
    /// Always accompanied by a `timed_out_pairs` bump, so
    /// `completeness_guaranteed()` is false and `classify --json` reports
    /// `"incomplete": true`. See [`crate::prep_deadline_enabled`].
    pub prep_timed_out: bool,
    /// #162: with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the global budget expired
    /// during CONVERSION, so only some of the ontology's axioms were converted
    /// and reasoned over. Sound (a subset of the axioms), and the answer is
    /// flagged incomplete like any cut preparation (`prep_timed_out` is set too,
    /// since the deadline has passed by the time preparation starts). Classes
    /// whose axioms were never reached may be missing from the hierarchy.
    pub conversion_timed_out: bool,
    /// A global budget was set but prep (conversion / saturation) was left
    /// **UNBOUNDED**, because the budget was already spent by the time prep bounding
    /// was decided.
    ///
    /// This is the deliberate fallback in [`prep_bounding_active`] — a budget that
    /// cannot be met should not cause prep to be abandoned and nothing returned. But
    /// until now the fallback was **unobservable**, and that cost two PRs: #61 and #62
    /// each fixed a `prep_deadline.rs` canary that silently stopped testing anything
    /// on a host whose `convert_ontology` outran a 1 ms budget. Both presented as
    /// host-speed-dependent flakes with no signal pointing at the cause.
    ///
    /// `false` when no global budget was set (there is nothing to bound against) and
    /// when the budget was honoured. Diagnostic only — it changes no verdict, and
    /// unlike [`Self::prep_timed_out`] it does NOT imply incompleteness: prep ran to
    /// completion, it simply ran unbudgeted.
    pub prep_unbounded_budget_spent: bool,
    /// #162: bounded prep was abandoned with an EMPTY closure and prep was re-run
    /// unbounded rather than returning 0 rows. Non-vacuity signal for the
    /// monotonicity fix — if this is never true, the dead zone is not being hit.
    pub prep_empty_retry: bool,
    /// `RUSTDL_UNREAD_ROLES`: what became of the existentials that nothing reads; `None` with
    /// `=0`, and on every entry point but [`classify_with_budget`].
    pub unread: Option<crate::unread::UnreadStats>,
}

impl ClassificationStats {
    /// The classes and pairs decided on a wedge `Sat` without the main tableau
    /// (`trust_sat`): `hyper_refuted_pairs + label_cache_pruned +
    /// snapshot_replay_not_subsumed + wedge_sat_probe_hits`, the `trusted_sat_refutations`
    /// field of `classify --json`. An exposure count, not a miss count: the wedge's `Sat`
    /// is not validated as a model (#661), so a class counted here may be unsatisfiable
    /// and a pair counted here may be subsumed; only `completeness_guaranteed()` covers
    /// them. Verdicts from [`Self::proven_rows`] are not counted: no wedge ran for them.
    #[must_use]
    pub fn trusted_sat_refutations(&self) -> usize {
        self.hyper_refuted_pairs
            + self.label_cache_pruned
            + self.snapshot_replay_not_subsumed
            + self.wedge_sat_probe_hits
    }

    /// The counter for prunes from a label set. Only a wedge `Sat`'s are part of
    /// [`Self::trusted_sat_refutations`].
    fn prunes_of(&mut self, origin: crate::LabelOrigin) -> &mut usize {
        match origin {
            crate::LabelOrigin::Wedge => &mut self.label_cache_pruned,
            crate::LabelOrigin::ProvenRow => &mut self.proven_row_pruned,
            crate::LabelOrigin::MainTableau => &mut self.tableau_model_pruned,
            crate::LabelOrigin::SharedModel => &mut self.shared_model_pruned,
        }
    }

    fn consistency_wedge_gaps(&self) -> (usize, usize) {
        (
            self.consistency_wedge_clauses_refused,
            self.consistency_wedge_clauses_deferred,
        )
    }

    /// Whether consistency rests on a trusted model after a second try of the pre-check that says
    /// what `self` does, and a run that said `trusted`. `verified`: see [`PrecheckCut`].
    pub(crate) fn trusted_after(
        &self,
        trusted: bool,
        verified: bool,
        internal: &InternalOntology,
    ) -> bool {
        if verified {
            crate::consistent_needs_cases(internal) && !self.consistency_undetermined
        } else {
            self.relies_on_trusted_consistency || trusted
        }
    }

    /// Take over what `decided`, a run whose pre-check was not cut, says about consistency. What
    /// the consistency probe of this run left open stays so.
    fn take_consistency_from(&mut self, decided: &Self) {
        self.consistency_probe_admitted |= decided.consistency_probe_admitted;
        self.consistency_probe_gave_up |= decided.consistency_probe_gave_up;
        self.consistency_undetermined =
            decided.consistency_undetermined || self.consistency_probe_gave_up;
        self.relies_on_trusted_consistency = decided.relies_on_trusted_consistency;
        self.consistency_wedge_clauses_refused = decided.consistency_wedge_clauses_refused;
        self.consistency_wedge_clauses_deferred = decided.consistency_wedge_clauses_deferred;
        self.string_check_incomplete =
            (self.string_check_incomplete).max(decided.string_check_incomplete);
        self.wedge_refire_cut |= decided.wedge_refire_cut;
        self.consistency_wedge_stalled = decided.consistency_wedge_stalled;
        self.consistency_wedge_merge_churn_stops = decided.consistency_wedge_merge_churn_stops;
        self.stalled_wedge_fallback = decided.stalled_wedge_fallback;
    }

    /// #558: store the trusted consistency wedge's gaps, masked to 0 when
    /// consistency does not rest on that wedge (set `relies_on_trusted_consistency`
    /// first).
    pub(crate) fn set_consistency_wedge_gaps(&mut self, (refused, deferred): (usize, usize)) {
        let trusted = self.relies_on_trusted_consistency;
        self.consistency_wedge_clauses_refused =
            if trusted && crate::report_wedge_clauses_refused_enabled() {
                refused
            } else {
                0
            };
        self.consistency_wedge_clauses_deferred = if trusted { deferred } else { 0 };
    }

    /// `true` iff these stats guarantee the hierarchy is complete — no missed
    /// subsumptions, silent or flagged.
    ///
    /// This is the honest calibration contract: `completeness_guaranteed()` ⟹
    /// `MISSED == 0`. Every condition below must hold:
    ///
    /// 1. `fragment` is [`FragmentClassification::PureEl`]: the saturator, the
    ///    engine that answers on that path, is complete (`Horn` is excluded,
    ///    #124; see the comment in the body);
    /// 2. no per-pair probe timed out (`timed_out_pairs == 0`; a preparation or
    ///    conversion timeout also bumps this and forces `OutOfFragment`);
    /// 3. the wedge was not blind to the role hierarchy (#214);
    /// 4. the wedge refused no clause (#353);
    /// 5. no candidate individual equality was left undecided (#354);
    /// 6. consistency was determined (#162);
    /// 7. no axiom was dropped at conversion (#246): the engine would otherwise
    ///    have reasoned over a strictly weaker KB than the input;
    /// 8. consistency does not rest on a trusted wedge `Sat` (#429). Unreachable
    ///    beside condition 1 today: `PureEl` admits no `ABox` assertion and no
    ///    nominal, so no individual exists and the consistency wedge never runs.
    ///    Kept so the invariant holds if `PureEl` ever admits one.
    /// 9. no universal role is used where its semantics could change an entailment
    ///    (#543, `universal_role_ordinary`), unless the KB is proved inconsistent:
    ///    rustdl reasons with `owl:topObjectProperty` as an ordinary property, which
    ///    misses entailments of `Δ × Δ` (`⊤ ⊑ ∃r.D`, `∃top.D ⊑ ⊥` is inconsistent).
    /// 12. no data key may need reasoning by cases (#589, `data_case_split_risk`),
    ///     unless the KB is proved inconsistent: data ranges are atoms to every engine,
    ///     so `∃d.{1,2} ⊑ E` from `hasValue(d,1) ⊑ E` and `hasValue(d,2) ⊑ E` is
    ///     missed while the pure-EL gate admits all three axioms.
    /// 13. no verdict rests on the clause set without #600's complex-disjointness
    ///     fallback because the run with it was cut (#613,
    ///     `complex_disjoint_unverified`).
    /// 14. no source axiom restricts a non-simple role outside OWL 2 DL (#692,
    ///     `nonsimple_out_of_profile`): the saturator does not merge on such a functional
    ///     role, and `RUSTDL_NONSIMPLE_DROP=1` drops the axioms, so with the rest pure EL
    ///     (a transitive role) the gate would otherwise certify a run that missed them.
    ///
    /// 16. no `DisjointClasses` or `DisjointUnion` axiom repeated a class (#775,
    ///     `collapsed_operands.class_disjointness`). The operands are a set (#538), so
    ///     nothing is missed under rustdl's reading; a list reader finds that class empty.
    ///
    /// Unless `RUSTDL_UNREAD_ROLES=0` they may be those of a run on an ontology with fewer axioms and
    /// the same entailments (`src/unread.rs`).
    ///
    /// `docs/assurance/completeness-guarantee-ledger.md` records each condition
    /// with its source issue, the CLI/Python field that reports it and the test
    /// that pins it, plus the signals deliberately left out. A new completeness
    /// signal needs a row there and a row in the table test in
    /// `tests/completeness_contract.rs`, in the same change.
    ///
    /// On `OutOfFragment` inputs it returns `false` even when nothing timed out,
    /// because the classifier relies on the wedge's `trust_sat` verdicts, which
    /// are sound but **not proven complete**: a spurious `Sat` on
    /// complement/disjunction structure can silently miss a subsumption the full
    /// tableau would find (measured on the ORE corpus — see
    /// `docs/paper-calibration-decomposition-2026-07-08.md`).
    #[must_use]
    pub fn completeness_guaranteed(&self) -> bool {
        // `Horn` is DELIBERATELY not here (#124). It is a property of the
        // CLAUSE SHAPE — "no disjunctive head, nothing deferred" — and was read
        // as a property of the RUN. The two came apart: on
        //
        //   X ⊑ ∃r.B,  Domain(r, ∃s.Z),  ∃s.Z ⊑ W        ⟹  X ⊑ W
        //
        // (Konclude and HermiT both derive it) the clausification is Horn and
        // `classify` reports NOTHING, while `subclass X W` answers `yes` — and
        // the certificate read clean. `CLAUDE.md` already records the
        // justification as false-as-implemented: "the shortcircuit ran the EL
        // saturator, not the hyper fixpoint". `saturator_complete_fragment`
        // learned the same lesson earlier and replaced its clausal test with a
        // strict allowlist; this arm had not.
        //
        // `PureEl` stays because it is gated by `is_pure_el`, whose contract is
        // that the SATURATOR — the engine that actually answers on that path —
        // is complete, with the `BareRoleDecls` proof for the admitted inert
        // declarations. That is an engine property, not a clause count.
        matches!(self.fragment, FragmentClassification::PureEl)
            && self.timed_out_pairs == 0
            && !self.wedge_refire_cut
            && !self.saturation_inverse_late
            && !self.wedge_hierarchy_blind
            && self.string_check_incomplete == 0
            && !self.wedge_abox_blind
            && !self.tbox_individuals_unseeded
            && self.wedge_clauses_refused == 0
            && self.complex_disjoint_unverified == 0
            && self.derived_same_undecided == 0
            && !self.consistency_undetermined
            && self.dropped.is_empty()
            // Other readers can retain a duplicate as a self-disjointness
            // constraint. Keep #538 semantics but withhold the certificate.
            && self.collapsed_operands.class_disjointness == 0
            && self.nonsimple_out_of_profile == 0
            && !self.relies_on_trusted_consistency
            && (!self.universal_role_ordinary || self.inconsistent)
            && (!self.data_case_split_risk || self.inconsistent)
    }
}

/// #448: close the classification matrix transitively (`RUSTDL_CLASSIFY_CLOSE_MATRIX`,
/// **default ON**; `=0` disables). Its own time is a median 0.33%, p95 0.8-1.0% and max
/// 1.05% of classify CPU (per-ontology medians; single runs up to 1.32%) on the 32
/// largest hybrid ORE ontologies (2026-11-04). See
/// [`EntailmentMatrix::close_transitively`].
pub(crate) fn classify_close_matrix_enabled() -> bool {
    std::env::var_os("RUSTDL_CLASSIFY_CLOSE_MATRIX").is_none_or(|v| v != "0")
}

/// #688: on a transitive matrix, let the direct-super read-off skip a super that
/// another super already covers (default **ON** since #688's flip;
/// `RUSTDL_FAST_DIRECT_SKIP=0` opts out).
/// Output is identical (membership and ascending order); the cost on a `⊑`-chain
/// of `N` classes drops from about `N³ log N` (10 of the 28 s of a 1,600-class
/// chain) to about `N² log N`. Applies only where the rows are known transitive;
/// see [`DirectSubsumerIndex::directs_of`].
pub(crate) fn fast_direct_skip_enabled() -> bool {
    std::env::var_os("RUSTDL_FAST_DIRECT_SKIP").is_none_or(|v| v != "0")
}

impl Classification {
    /// #688: the satisfiable rows are now transitive (just closed, or a complete
    /// saturation fixpoint), so the covered-super skip is exact. Takes the flag
    /// value now, at construction.
    fn mark_rows_transitive(&mut self) {
        self.skip_covered_supers = fast_direct_skip_enabled();
    }

    /// Whether the direct supers are read off in the way that needs transitive rows. For tests.
    #[doc(hidden)]
    #[must_use]
    pub fn skips_covered_supers(&self) -> bool {
        self.skip_covered_supers
    }

    fn finish_hierarchy(
        &mut self,
        internal: &InternalOntology,
        reported: &ReportedClasses,
        prepared: &PreparedOntology,
        deadline: Option<std::time::Instant>,
    ) {
        // A cut pair cannot invalidate positive proofs on other paths.
        // A new inclusion between singleton classes must be reversed too.
        let paths = prepared.wedge_hierarchy_blind()
            && crate::classify_role_hierarchy_enabled()
            && path_domains::infer(self, internal, reported, &prepared.hierarchy, deadline);
        self.reverse_singleton_edges(internal);
        self.close_matrix();
        if paths {
            path_domains::propagate_empty(self, internal, reported);
        }
    }

    /// If B ≡ {b} and A ≡ {a}, B ⊑ A entails b=a. Reverse only
    /// proven edges between inhabited singletons. Ordinary subclasses
    /// of A may be empty. The usual closure carries these edges through
    /// intermediate classes and down to their descendants.
    fn reverse_singleton_edges(&mut self, internal: &InternalOntology) {
        let mut singletons = HashSet::new();
        for ax in &internal.axioms {
            let Axiom::EquivalentClasses(xs) = ax else {
                continue;
            };
            if !xs
                .iter()
                .any(|x| matches!(internal.concepts.get(*x), ConceptExpr::Nominal(_)))
            {
                continue;
            }
            for x in xs {
                if let ConceptExpr::Atomic(id) = internal.concepts.get(*x)
                    && let Some(&i) = self.index.get(internal.vocabulary.class_iri(*id))
                    && !self.unsatisfiable_idxs.contains(&i)
                {
                    singletons.insert(i);
                }
            }
        }
        for &i in &singletons {
            for j in self.entailed.row_ascending(i) {
                if i != j && singletons.contains(&j) {
                    self.entailed.insert(j, i);
                }
            }
        }
    }

    /// #448: make the matrix transitive, so `is_subclass` agrees with the hierarchy
    /// that `direct_subsumers` hands out. Runs at construction, before the lazily
    /// built `direct_index` exists. A no-op on an already transitive matrix.
    fn close_matrix(&mut self) {
        if !classify_close_matrix_enabled() {
            return;
        }
        let t = std::time::Instant::now();
        let added = self.entailed.close_transitively(&self.unsatisfiable_idxs);
        self.mark_rows_transitive();
        self.stats.matrix_closure_added_pairs += added;
        self.stats.matrix_closure_us += u64::try_from(t.elapsed().as_micros()).unwrap_or(u64::MAX);
        self.stats.matrix_closure_runs += 1;
    }
}

impl Classification {
    /// Every declared class IRI in insertion order.
    #[must_use]
    pub fn classes(&self) -> &[String] {
        &self.classes
    }

    /// True iff `classes[i] ⊑ classes[j]`.
    ///
    /// INVARIANT (the sparse-row contract): a satisfiable class's row
    /// normally contains only satisfiable supers — the builders skip
    /// unsatisfiable `j` when filling a satisfiable row `i`. EXCEPTION
    /// (#448): the top-down driver's closure seed keeps a told unsat super
    /// of a class whose own unsat probe was cut, and the matrix closure
    /// carries such a "stray" column to the class's subsumees. Each stray
    /// is a sound pair, and a row holding one belongs to a class that is in
    /// fact unsat but not reported so: a MISS that the seed class's `(c, c)`
    /// undecided marker flags, while a subsumee that inherits the stray
    /// carries no marker of its own. An
    /// unsatisfiable `i` subsumes everything (⊥ ⊑ *); its row is NOT
    /// materialized, so the short-circuit below is the ONLY place that
    /// fact is reintroduced. Every accessor MUST route through here —
    /// no accessor may touch a raw row.
    fn entails(&self, i: usize, j: usize) -> bool {
        self.unsatisfiable_idxs.contains(&i) || self.entailed.row_contains(i, j)
    }

    /// True iff `sub ⊑ sup` is entailed by the ontology.
    /// Returns `false` if either IRI is not a declared class
    /// (callers wanting a hard error should use
    /// [`crate::is_subclass_of`] directly).
    ///
    /// `owl:Thing` / `owl:Nothing` are the built-in `⊤` / `⊥`, never classes of
    /// the taxonomy (#427). `C ⊑ ⊤` and `⊥ ⊑ C` are true, `C ⊑ ⊥` is `C`'s
    /// unsatisfiability and `⊤ ⊑ ⊥` the ontology's inconsistency. `⊤ ⊑ C` is not
    /// materialised by classification, so it reads `false` like any fact this
    /// object does not hold; ask [`crate::is_subclass_of`] for it.
    #[must_use]
    pub fn is_subclass(&self, sub: &str, sup: &str) -> bool {
        use owl_dl_core::{OWL_NOTHING_IRI, OWL_THING_IRI};
        let known = |c: &str| owl_dl_core::is_builtin_class_iri(c) || self.index.contains_key(c);
        if !known(sub) || !known(sup) {
            return false;
        }
        if sup == OWL_THING_IRI || sub == OWL_NOTHING_IRI {
            return true;
        }
        if sub == OWL_THING_IRI {
            // On an inconsistent ontology everything holds; otherwise not known.
            return self.stats.inconsistent;
        }
        let i = self.index[sub];
        if sup == OWL_NOTHING_IRI {
            return self.unsatisfiable_idxs.contains(&i) || self.stats.inconsistent;
        }
        self.entails(i, self.index[sup])
    }

    /// All classes equivalent to `c` (including `c` itself), in
    /// ascending id order. Empty if `c` is not declared in the
    /// ontology.
    #[must_use]
    pub fn equivalent_classes(&self, c: &str) -> Vec<&str> {
        let Some(&i) = self.index.get(c) else {
            return Vec::new();
        };
        if self.unsatisfiable_idxs.contains(&i) {
            // All unsatisfiable classes are mutually equivalent (≡ ⊥).
            // Their rows are elided, so read the unsat set directly
            // (sorted ascending — the old `(0..n)` scan order).
            let mut idxs: Vec<usize> = self.unsatisfiable_idxs.iter().copied().collect();
            idxs.sort_unstable();
            return idxs.into_iter().map(|j| self.classes[j].as_str()).collect();
        }
        // Satisfiable subject: candidates are i's supers (satisfiable, by
        // the `entails` invariant, except for its #448 strays: a stray `u`
        // then lists as a peer, sound since `i` is in fact unsat) — O(k).
        // Merge the reflexive `i` in sorted position so the output
        // stays ascending even if a row ever lacked its reflexive bit.
        let mut candidates = self.entailed.row_ascending(i);
        if let Err(pos) = candidates.binary_search(&i) {
            candidates.insert(pos, i);
        }
        candidates
            .into_iter()
            .filter(|&j| self.entails(i, j) && self.entails(j, i))
            .map(|j| self.classes[j].as_str())
            .collect()
    }

    /// The Hasse-direct super-classes of `c`: every `D` with
    /// `c ⊑ D`, `D ≢ c`, and no intermediate `E ≠ c, D` such that
    /// `c ⊑ E ⊑ D`. Empty if `c` is not declared. Ascending id order.
    #[must_use]
    /// [`Self::direct_subsumers`] for TAXONOMY OUTPUT: empty when `c` is
    /// unsatisfiable.
    ///
    /// `direct_subsumers` is mathematically right for an unsatisfiable `c` — it
    /// denotes `⊥`, so every MINIMAL satisfiable class is a direct subsumer of
    /// it — but as taxonomy output that is a spurious parent set, and a large
    /// one. This is the exact argument `build_classify_json` already records for
    /// excluding unsatisfiable classes from `equivalent_groups`: "they are all
    /// mutually equivalent (≡ ⊥) … they belong in `unsatisfiable` (the bottom
    /// node)". The equivalence half was excluded; the direct-edge half was not.
    ///
    /// It is not a small discrepancy. On `ore_ont_12567` (232,084 classes, 4,202
    /// unsatisfiable) each unsatisfiable class emitted 180,328 direct edges:
    /// 4,202 × 180,328 = 757,738,256 rows, **99.97%** of a 758-million-row,
    /// ~21 GB output, against 256,785 rows for all satisfiable subjects combined
    /// and 513,554 `SubClassOf` axioms in Konclude's taxonomy for the same file.
    /// Emitting them also dominated the wall, since each costs an `O(n)` scan.
    ///
    /// Nothing is lost: an unsatisfiable class is reported in
    /// `unsatisfiable_classes`, and "⊑ everything" follows from that.
    pub fn taxonomy_direct_subsumers(&self, c: &str) -> Vec<&str> {
        match self.index.get(c) {
            Some(&i) if self.unsatisfiable_idxs.contains(&i) => Vec::new(),
            _ => self.direct_subsumers(c),
        }
    }

    pub fn direct_subsumers(&self, c: &str) -> Vec<&str> {
        let Some(&i) = self.index.get(c) else {
            return Vec::new();
        };
        if fast_direct_subsumers_enabled() {
            return self.direct_subsumers_fast(i);
        }
        // First: every strict super (i ⊑ j, not j ⊑ i), ascending.
        let strict_supers: Vec<usize> = if self.unsatisfiable_idxs.contains(&i) {
            // Degenerate case: an unsatisfiable subject subsumes
            // everything and its row is elided — keep the full `0..n`
            // scan (rare; correctness over speed here).
            (0..self.classes.len())
                .filter(|&j| j != i && self.entails(i, j) && !self.entails(j, i))
                .collect()
        } else {
            // O(k): i's row lists exactly its supers, ascending.
            self.entailed
                .row_ascending(i)
                .into_iter()
                .filter(|&j| j != i && !self.entails(j, i))
                .collect()
        };
        // Then: prune any `j` for which there is a `k` strictly
        // between i and j (i ⊑ k ⊑ j, neither equivalent).
        strict_supers
            .iter()
            .copied()
            .filter(|&j| {
                !strict_supers
                    .iter()
                    .any(|&k| k != j && self.entails(k, j) && !self.entails(j, k))
            })
            .map(|j| self.classes[j].as_str())
            .collect()
    }

    /// Hoisted equivalent of [`Self::direct_subsumers`]'s body, behind
    /// [`fast_direct_subsumers_enabled`]. Returns the SAME classes in the SAME
    /// (ascending) order — this is a re-association of the same predicate, not an
    /// approximation.
    ///
    /// Write `S(i)` for `i`'s strict supers and `strict(k)` for `k`'s. The slow
    /// path keeps `j ∈ S(i)` iff no `k ∈ S(i)` has `k ≠ j ∧ k ⊑ j ∧ j ⋢ k`. Every
    /// `k ∈ S(i)` is satisfiable (an unsatisfiable `k` has `entails(k, i)` true, so
    /// the `!entails(j, i)` filter already dropped it), hence `entails(k, j)` is
    /// exactly `j ∈ row(k)` — so that condition is precisely `j ∈ strict(k)`.
    /// The predicate is therefore `j ∈ S(i) \ ⋃_{k ∈ S(i)} strict(k)`, and the
    /// `strict(·)` sets are subject-independent: computed once, reused for all `n`
    /// subjects.
    ///
    /// The unsatisfiable subject is the same identity taken to its limit. Its row
    /// is elided, so `entails(i, ·)` is unconditionally true and `entails(j, i)` is
    /// true exactly for the other unsatisfiable `j` — giving `S(i) = ` *all*
    /// satisfiable classes, the same set for every unsatisfiable `i`. Applying the
    /// same `S(i) \ ⋃ strict(k)` predicate leaves the classes that are nobody's
    /// strict super, i.e. the MINIMAL satisfiable ones (`⊥` sits at the bottom).
    /// Computed once as `minimal_sat` rather than by an `O(n²)` rescan per
    /// unsatisfiable class.
    fn direct_subsumers_fast(&self, i: usize) -> Vec<&str> {
        let idx = self.direct_index.get_or_init(|| self.build_direct_index());
        if self.unsatisfiable_idxs.contains(&i) {
            return idx
                .minimal_sat
                .iter()
                .map(|&j| self.classes[j as usize].as_str())
                .collect();
        }
        let supers = &idx.strict[i];
        if self.skip_covered_supers
            && let Some(directs) = idx.directs_of(supers)
        {
            return directs
                .into_iter()
                .map(|j| self.classes[j as usize].as_str())
                .collect();
        }
        // `marked` = ⋃ strict(k) over k ∈ S(i). Sorted + deduped rather than a
        // per-call n-bit set: |marked| is bounded by Σ|strict(k)|, which on real
        // hierarchies is tiny next to n.
        let mut marked: Vec<u32> = Vec::new();
        for &k in supers {
            marked.extend_from_slice(&idx.strict[k as usize]);
        }
        marked.sort_unstable();
        marked.dedup();
        supers
            .iter()
            .filter(|j| marked.binary_search(j).is_err())
            .map(|&j| self.classes[j as usize].as_str())
            .collect()
    }

    /// Build [`DirectSubsumerIndex`]. `O(Σ|row|)` plus one `O(n)` maximality scan.
    /// Uses [`Self::entails`] for every membership question, so it cannot diverge
    /// from the slow path's notion of "strict super".
    fn build_direct_index(&self) -> DirectSubsumerIndex {
        let n = self.classes.len();
        let mut strict: Vec<Vec<u32>> = vec![Vec::new(); n];
        // Unsatisfiable rows are elided, so `strict` is left empty for them; their
        // answer comes from `minimal_sat` instead.
        for (i, row) in strict.iter_mut().enumerate() {
            if self.unsatisfiable_idxs.contains(&i) {
                continue;
            }
            *row = self
                .entailed
                .row_ascending(i)
                .into_iter()
                .filter(|&j| j != i && !self.entails(j, i))
                .map(|j| u32::try_from(j).expect("class index fits in u32"))
                .collect();
        }
        // A satisfiable class is MINIMAL iff it is no satisfiable class's strict
        // super. (Only computed once — it is the answer for every unsatisfiable
        // subject, and there may be thousands of those.)
        let mut has_strict_subclass = FixedBitSet::with_capacity(n);
        for row in &strict {
            for &j in row {
                has_strict_subclass.insert(j as usize);
            }
        }
        let minimal_sat: Vec<u32> = (0..n)
            .filter(|i| !self.unsatisfiable_idxs.contains(i) && !has_strict_subclass.contains(*i))
            .map(|i| u32::try_from(i).expect("class index fits in u32"))
            .collect();
        DirectSubsumerIndex {
            strict,
            minimal_sat,
        }
    }

    /// A consistent ontology without classes.
    pub(crate) fn blank() -> Self {
        let fragment = FragmentClassification::OutOfFragment;
        let mut c = classify_inconsistent(Vec::new(), HashMap::new(), fragment);
        c.stats.inconsistent = false;
        c
    }

    /// The result for an inconsistent `internal`.
    pub(crate) fn inconsistent(internal: &InternalOntology) -> Self {
        let classes = ReportedClasses::collect(internal).iris().to_vec();
        let index = classes.iter().cloned().zip(0..).collect();
        let mut c = classify_inconsistent(classes, index, analyze_fragment(internal));
        c.stats.shared_model = Some(crate::shared_model::not_asked());
        c
    }

    /// `self`, or that of an inconsistent ontology, after a second try of the pre-check found
    /// a wedge model ([`crate::data_check_after_sat`]).
    pub(crate) fn with_data_check(
        mut self,
        internal: &InternalOntology,
        closure: &owl_dl_saturation::Subsumers,
        global_deadline: Option<Instant>,
    ) -> Self {
        let (data, probe) = crate::data_check_after_sat(internal, closure, global_deadline);
        self.stats.consistency_probe_admitted |= probe;
        if data == crate::FastPathDataVerify::Inconsistent {
            return Self::inconsistent(internal);
        }
        apply_fast_path_data_verify(&mut self, data);
        self
    }

    /// The result after a second try of the pre-check that decided, as `late` says.
    /// `verified`: see [`PrecheckCut`].
    pub(crate) fn after_second_try(
        mut self,
        late: Self,
        verified: bool,
        internal: &InternalOntology,
    ) -> Self {
        if late.stats.inconsistent {
            return late;
        }
        let trusted = self.stats.relies_on_trusted_consistency;
        let gaps = self.stats.consistency_wedge_gaps();
        self.stats.take_consistency_from(&late.stats);
        self.stats.relies_on_trusted_consistency =
            self.stats.trusted_after(trusted, verified, internal);
        let new = late.stats.consistency_wedge_gaps();
        self.stats
            .set_consistency_wedge_gaps((gaps.0.max(new.0), gaps.1.max(new.1)));
        self
    }

    pub(crate) fn without_shared_model(&mut self) {
        self.stats.shared_model = None;
    }

    /// A model of every axiom was checked: nothing rests on the consistency wedge.
    pub(crate) fn consistency_is_proved(&mut self) {
        self.stats.relies_on_trusted_consistency = false;
        self.stats.consistency_undetermined = false;
        self.stats.set_consistency_wedge_gaps((0, 0));
    }

    /// Per-call instrumentation for this classification: how many
    /// subsumption queries each engine handled, and how many
    /// unsatisfiable classes each engine flagged.
    #[must_use]
    pub fn stats(&self) -> ClassificationStats {
        self.stats.clone()
    }

    /// All declared classes that are equivalent to `⊥` — i.e. classes
    /// the ontology proves to be empty.
    #[must_use]
    pub fn unsatisfiable_classes(&self) -> Vec<&str> {
        let mut out: Vec<&str> = self
            .unsatisfiable_idxs
            .iter()
            .map(|&i| self.classes[i].as_str())
            .collect();
        out.sort_unstable();
        out
    }

    /// The `(sub, sup)` IRI pairs whose subsumption probe timed out at the
    /// configured deadline — the flagged-undecided set. A timed-out pair is
    /// reported "not subsumed" but recorded here, so a consumer knows
    /// exactly which subsumptions are unverified (the anytime contract).
    /// A pair the #448 closure recovered (it follows from recorded subsumptions) is
    /// left out, so the list can be shorter than `stats.timed_out_pairs`.
    #[must_use]
    pub fn undecided_pairs(&self) -> Vec<(&str, &str)> {
        self.stats
            .timed_out_pair_ids
            .iter()
            // #448: a cut pair the transitive closure recovered is decided after all.
            // `(c, c)` markers (a cut unsat probe, #219) are reflexive and always kept.
            .filter(|&&(i, j)| i == j || !self.entails(i as usize, j as usize))
            .map(|&(i, j)| {
                (
                    self.classes[i as usize].as_str(),
                    self.classes[j as usize].as_str(),
                )
            })
            .collect()
    }

    /// `true` iff the reported hierarchy is **guaranteed complete** — no missed
    /// subsumptions, silent or flagged. Delegates to
    /// [`ClassificationStats::completeness_guaranteed`], which documents the
    /// conditions; `docs/assurance/completeness-guarantee-ledger.md` lists each
    /// one with its source issue and the surfaces that report it.
    ///
    /// A `false` here does *not* mean the hierarchy is incomplete — only that
    /// completeness is not *guaranteed*. Callers needing a proof-carrying
    /// hierarchy should treat `false` as "verify externally".
    #[must_use]
    pub fn completeness_guaranteed(&self) -> bool {
        self.stats.completeness_guaranteed()
    }
}

/// Compute the full subsumption hierarchy of `ontology` over every
/// declared named class. Returns a [`Classification`] from which
/// callers can query subsumption, equivalence, direct super-classes,
/// and the unsatisfiable-class set.
///
/// Uses the top-down traversal of the partial hierarchy
/// (`n × depth × branching` tableau calls). On every real-ontology
/// workload measured (pizza, family, RO, SIO, GO) top-down is
/// faster than the naive `n²` pair sweep; the latter remains
/// available as [`classify_n2`] for benchmarking and regression
/// cross-checks.
///
/// # Errors
///
/// See [`ReasonError`]. Any single subsumption check that errors
/// (e.g. an unsupported role chain) aborts classification with that
/// error — partial results are not surfaced.
pub fn classify<A: ForIRI>(ontology: &SetOntology<A>) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    let source = crate::shared_model::Source::new(ontology);
    classify_top_down_source(&internal, source.as_ref(), None, None, Some(Instant::now()))
}

/// Like [`classify`] but each pairwise tableau query is bounded by
/// `per_pair_timeout`. Pairs that exceed the timeout default to
/// `not subsumed` in the entailment matrix (sound under-approximation)
/// and bump [`ClassificationStats::timed_out_pairs`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_with_timeout<A: ForIRI>(
    ontology: &SetOntology<A>,
    per_pair_timeout: std::time::Duration,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    let source = crate::shared_model::Source::new(ontology);
    classify_top_down_source(
        &internal,
        source.as_ref(),
        Some(per_pair_timeout),
        None,
        Some(Instant::now()),
    )
}

/// Classify under a single GLOBAL wall-clock budget: the whole run shares
/// one absolute deadline. Pairs not confirmed by the deadline are reported
/// "not subsumed" and recorded in `undecided_pairs()` (sound
/// under-approximation — nothing is asserted on timeout, only omitted).
///
/// The deadline is shared across all probes in the run. Every probe uses
/// that absolute `Instant` as its `decide_with_deadline` target; a probe
/// reached late has little/no budget → times out → undecided.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_with_global_deadline<A: ForIRI>(
    ontology: &SetOntology<A>,
    budget: std::time::Duration,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let t0 = Instant::now();
    let internal = convert_ontology(ontology)?;
    let source = crate::shared_model::Source::new(ontology);
    let deadline = budget_origin(t0, budget) + budget;
    classify_top_down_source(
        &internal,
        source.as_ref(),
        None,
        Some(deadline),
        Some(Instant::now()),
    )
}

/// Where a global budget's clock starts.
///
/// Historically it started AFTER `convert_ontology`, so a caller's "1 ms" was
/// really "conversion + 1 ms" — and conversion is itself a multi-second DNF on
/// some ORE inputs (`ore_ont_10926`: 23.8 s). Under
/// [`crate::prep_deadline_enabled`] the clock starts at the call instead, which
/// is what the caller asked for; conversion is still not INTERRUPTIBLE (a known
/// residual), but it no longer silently extends the promise. Flag off ⇒ the
/// pre-existing origin, exactly.
fn budget_origin(call_instant: Instant, budget: std::time::Duration) -> Instant {
    if prep_bounding_active(call_instant, budget) {
        call_instant
    } else {
        Instant::now()
    }
}

/// Whether prep (conversion / saturation) should be held to the caller's global
/// budget on THIS run.
///
/// `prep_deadline_enabled()` alone was not enough, and the failure was measured.
/// Charging prep against the budget is right when the budget can still be met,
/// but when it is ALREADY exhausted by work that cannot be interrupted the
/// result is the worst of both: `ore_ont_7192` at a 3 s budget paid its full
/// ~18 s of parse + conversion and returned **0 rows**, where the unbounded-prep
/// path returned all **50,753**. Nothing is served by spending the wall and then
/// reporting nothing.
///
/// **Why prep cannot simply be interrupted.** The dominant cost is horned-owl
/// PARSING, which is external and finishes before rustdl is entered at all:
/// measured parse share of pre-deadline cost is **54–67%** (`ore_ont_7192`
/// 10.4 s parse / 7.6 s convert; `10926` 12.7 / 10.6; `2574` 2.8 / 1.4). So even
/// a fully interruptible `convert_ontology` could not honour a budget smaller
/// than the parse, and the run would still return nothing — just sooner.
///
/// So: honour the budget while it is still meetable, and fall back to
/// unbounded prep once it is not. That makes the bounded path **never worse than
/// the unbounded one** — identical behaviour in the blown-budget case, and the
/// measured wall saving (−34.7% over 45 ontologies at a 20 s budget, row counts
/// identical on all 45) everywhere else.
fn prep_bounding_active(call_instant: Instant, budget: std::time::Duration) -> bool {
    prep_bounding_decision(call_instant, budget).0
}

/// `(bound_prep, budget_already_spent)` — the same decision as
/// [`prep_bounding_active`] plus WHY, so the fallback can be reported in
/// [`ClassificationStats::prep_unbounded_budget_spent`] instead of being invisible.
///
/// `budget_already_spent` is true only in the case that matters: the flag is on, so
/// the caller asked for bounded prep, and the budget was gone before the decision
/// point. Flag-off is not reported — that is the caller switching the feature off,
/// not a budget that could not be met.
fn prep_bounding_decision(call_instant: Instant, budget: std::time::Duration) -> (bool, bool) {
    if !crate::prep_deadline_enabled() {
        return (false, false);
    }
    // Hard mode always bounds prep, so nothing is ever left unbounded to report.
    if crate::hard_global_deadline_enabled() {
        return (true, false);
    }
    let within = Instant::now() < call_instant + budget;
    (within, !within)
}

#[cfg(test)]
mod prep_bounding_tests {
    use super::prep_bounding_active;
    use std::sync::Mutex;
    use std::time::{Duration, Instant};

    /// Serialises the env mutation below; these tests must not race each other.
    static ENV_MUTEX: Mutex<()> = Mutex::new(());

    struct EnvGuard(Option<std::ffi::OsString>);

    impl EnvGuard {
        #[allow(unsafe_code)]
        fn set(value: Option<&str>) -> Self {
            let prior = std::env::var_os("RUSTDL_PREP_DEADLINE");
            // SAFETY: every mutation of this variable in this module happens
            // while ENV_MUTEX is held by the caller, so there is no concurrent
            // access.
            unsafe {
                match value {
                    Some(v) => std::env::set_var("RUSTDL_PREP_DEADLINE", v),
                    None => std::env::remove_var("RUSTDL_PREP_DEADLINE"),
                }
            }
            Self(prior)
        }
    }

    impl Drop for EnvGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            // SAFETY: as above — the caller still holds ENV_MUTEX.
            unsafe {
                match self.0.take() {
                    Some(v) => std::env::set_var("RUSTDL_PREP_DEADLINE", v),
                    None => std::env::remove_var("RUSTDL_PREP_DEADLINE"),
                }
            }
        }
    }

    /// Budget still meetable ⇒ bound prep. This is what buys the measured
    /// −37.4% wall at a generous budget.
    #[test]
    fn bounds_prep_while_the_budget_is_meetable() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = EnvGuard::set(Some("1"));
        assert!(prep_bounding_active(
            Instant::now(),
            Duration::from_secs(60)
        ));
    }

    /// THE FIX. A budget already consumed by uninterruptible parse + conversion
    /// must fall back to UNBOUNDED prep. Without this, `ore_ont_7192` at a 3 s
    /// budget paid its full ~18 s of prep and returned 0 rows instead of 50,753.
    #[test]
    fn falls_back_once_the_budget_is_already_blown() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = EnvGuard::set(Some("1"));
        let long_ago = Instant::now()
            .checked_sub(Duration::from_secs(30))
            .expect("monotonic clock is well past 30s since boot");
        assert!(
            !prep_bounding_active(long_ago, Duration::from_secs(3)),
            "a blown budget must NOT bound prep: bounding it spends the whole \
             prep wall and then reports nothing"
        );
    }

    /// `=0` reverts regardless of remaining budget.
    #[test]
    fn flag_off_never_bounds_prep() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = EnvGuard::set(Some("0"));
        assert!(!prep_bounding_active(
            Instant::now(),
            Duration::from_secs(60)
        ));
    }

    /// Default is ON since the 2026-08-17 flip, so an UNSET var must bound a
    /// meetable budget. Pins the default against silent reversion.
    #[test]
    fn default_is_on() {
        let _lock = ENV_MUTEX
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _g = EnvGuard::set(None);
        assert!(prep_bounding_active(
            Instant::now(),
            Duration::from_secs(60)
        ));
    }
}

/// Classify with BOTH a per-pair tableau deadline and a global wall-clock
/// budget — the recommended bounded entry point. Each probe is cut at
/// `min(per_pair, remaining global)` (see [`effective_deadline`]); `per_pair`
/// bounds any single pair, `global_budget` bounds the total wall so the run
/// can't grow with the pair count. Either may be `None` (that bound absent;
/// both `None` ⇒ the unbounded top-down classify).
///
/// **Sound** at every setting: a cut probe defaults to "not subsumed"
/// (FP=0; the hierarchy may MISS a real subsumption — inspect
/// [`ClassificationStats`]`::complete` / `timed_out_pairs`).
///
/// Without a `global_budget` it first leaves out the axioms `A ⊑ ∃r.F` that nothing reads
/// (`src/unread.rs`; `RUSTDL_UNREAD_ROLES=0` turns that off). This is the only entry point that does.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_with_budget<A: ForIRI>(
    ontology: &SetOntology<A>,
    per_pair_timeout: Option<std::time::Duration>,
    global_budget: Option<std::time::Duration>,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let began = Instant::now();
    if !crate::unread::unread_roles_enabled() {
        return classify_source(ontology, per_pair_timeout, global_budget, began);
    }
    let (c, unread) = if global_budget.is_some() {
        // A run on the whole ontology after one on the reduced one has less of a global budget left
        // than today's only run, so it could lose answers.
        (
            None,
            crate::unread::UnreadStats::not_used("a global time limit is set"),
        )
    } else {
        crate::unread::classify(ontology, |internal, source| {
            // If consistency stays undetermined, the whole ontology is classified.
            classify_top_down_source(internal, Some(source), per_pair_timeout, None, None)
        })
    };
    let mut c = match c {
        Some(c) => c,
        None => classify_source(ontology, per_pair_timeout, global_budget, began)?,
    };
    c.stats.unread = Some(unread);
    Ok(c)
}

/// [`classify_with_budget`], which `began` then, on the axioms as they are.
pub(crate) fn classify_source<A: ForIRI>(
    ontology: &SetOntology<A>,
    per_pair_timeout: Option<std::time::Duration>,
    global_budget: Option<std::time::Duration>,
    began: Instant,
) -> Result<Classification, ReasonError> {
    let t0 = Instant::now();
    // #162: in hard mode conversion is held to the budget too. A cut conversion
    // is a subset of the axioms, so the answer stays sound; the deadline has then
    // passed, so preparation is cut at once and reported as `prep_timed_out`.
    let convert_deadline = global_budget
        .filter(|_| {
            crate::prep_deadline_enabled()
                && crate::hard_global_deadline_enabled()
                && crate::convert_deadline_enabled()
        })
        .map(|b| t0 + b);
    let (internal, conversion_cut) =
        owl_dl_core::convert::convert_ontology_with_deadline(ontology, convert_deadline)?;
    // Decide prep bounding ONCE and keep the reason, so the fallback is reportable.
    // Note the decision point is AFTER `convert_ontology` — that is exactly why a
    // budget smaller than conversion cost reads as already-spent, which is the
    // mechanism behind the #61/#62 canary flakes.
    let (global_deadline, budget_spent) = match global_budget {
        Some(b) => {
            let (bound, spent) = prep_bounding_decision(t0, b);
            let origin = if bound { t0 } else { Instant::now() };
            (Some(origin + b), spent)
        }
        None => (None, false),
    };
    let source = crate::shared_model::Source::new(ontology);
    let mut c = classify_top_down_source(
        &internal,
        source.as_ref(),
        per_pair_timeout,
        global_deadline,
        Some(began),
    )?;
    c.stats.prep_unbounded_budget_spent = budget_spent;
    if conversion_cut {
        mark_conversion_cut(&mut c);
    }
    Ok(c)
}

/// A cut conversion leaves a partial ontology, which preparation may finish
/// "completely" (an empty one certainly does). So set the same three signals as
/// [`classify_prep_timeout`] here, whatever preparation reported: the answer
/// covers only the converted axioms. An inconsistency found in a subset of the
/// axioms is genuine, so `inconsistent` is left alone.
fn mark_conversion_cut(c: &mut Classification) {
    c.stats.conversion_timed_out = true;
    if c.stats.prep_timed_out {
        return;
    }
    c.stats.prep_timed_out = true;
    c.stats.fragment = FragmentClassification::OutOfFragment;
    if crate::classify_inconsistency_enabled() && !c.stats.inconsistent {
        c.stats.consistency_undetermined = true;
    }
    c.stats.timed_out_pairs += 1;
    if !c.classes.is_empty() {
        c.stats.timed_out_pair_ids.push((0, 0));
    }
}

/// Naive `n²` pair-sweep classifier. Kept for benchmarking and
/// regression cross-checks against [`classify`]. On real workloads
/// it is consistently 2× slower than the default top-down path; new
/// code should prefer [`classify`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_n2<A: ForIRI>(ontology: &SetOntology<A>) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    classify_internal(&internal)
}

/// Naive `n²` pair-sweep classifier with a per-pair tableau
/// deadline. Counterpart to [`classify_with_timeout`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_n2_with_timeout<A: ForIRI>(
    ontology: &SetOntology<A>,
    per_pair_timeout: std::time::Duration,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    classify_internal_with_timeout(&internal, Some(per_pair_timeout))
}

/// Saturation-only classifier. Skips every tableau probe (both
/// per-class satisfiability and per-pair subsumption) and returns
/// the hierarchy derivable from the EL saturation closure alone.
///
/// The result is a **sound under-approximation** of the true
/// hierarchy:
/// - every reported subsumption is genuinely entailed;
/// - subsumptions that require tableau reasoning to confirm
///   (cardinality, disjunction-with-clash, nominal merges, …)
///   are missed;
/// - classes that are unsatisfiable only via tableau reasoning
///   are reported as satisfiable;
/// - an inconsistency only the tableau can find goes undetected, so
///   off the pure-EL fragment `consistency_undetermined` is set (#539).
///
/// On hybrid SROIQ workloads where saturation handles ≥ 95% of
/// real subsumptions (e.g. SIO: 10 440 saturation hits vs 5
/// tableau hits, a 0.05% loss) this mode is dramatically faster
/// than the default [`classify`] — the per-pair tableau timeouts
/// that bound the default wall are simply skipped. On SROIQ-heavy
/// workloads (pizza: 19% of subsumptions need tableau) the loss
/// is larger; check the per-ontology trade-off before using.
///
/// `ClassificationStats::pure_el_mode` is `true` regardless of
/// whether the input is structurally pure-EL — it indicates the
/// classifier *behaved* as the pure-EL path, i.e. closure-only.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_saturation_only<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    classify_saturation_only_internal(&internal)
}

/// [`classify_saturation_only`] with a limit on the time, counted from here. It is for
/// `RUSTDL_SAT_INVERSE` only, which can take many times as long as the rest; the rest has no
/// limit, as without a budget.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_saturation_only_with_budget<A: ForIRI>(
    ontology: &SetOntology<A>,
    budget: Option<std::time::Duration>,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let deadline = budget.map(|b| Instant::now() + b);
    let internal = convert_ontology(ontology)?;
    classify_saturation_only_until(&internal, deadline)
}

pub(crate) fn classify_saturation_only_internal(
    internal: &InternalOntology,
) -> Result<Classification, ReasonError> {
    classify_saturation_only_until(internal, None)
}

fn classify_saturation_only_until(
    internal: &InternalOntology,
    inverse_deadline: Option<Instant>,
) -> Result<Classification, ReasonError> {
    let reported = ReportedClasses::collect(internal);
    let index: HashMap<String, usize> = reported
        .iris()
        .iter()
        .enumerate()
        .map(|(i, iri)| (iri.clone(), i))
        .collect();
    let closure = {
        let _inverse = owl_dl_saturation::InverseDeadline::whole(inverse_deadline);
        saturate(internal)
    };
    let fragment = analyze_fragment(internal);
    let pure_el = matches!(fragment, FragmentClassification::PureEl);
    let mut h = classify_pure_el(internal, &reported, &index, &closure, fragment);
    // #688: an unbounded saturation is a complete, transitive fixpoint.
    // Not if `RUSTDL_SAT_INVERSE` ran out of time.
    if !closure.inverse_late() {
        h.mark_rows_transitive();
    }
    // #557: as the other classify entry points do; without it a dropped axiom (a
    // SWRL rule, `HasKey`) left `completeness_guaranteed` true on this path.
    h.stats.dropped = internal.dropped.clone();
    h.stats.universal_role_ordinary =
        owl_dl_core::top_bottom_roles::universal_role_ordinary(internal);
    h.stats.data_case_split_risk = owl_dl_core::convert::data_case_split_risk(internal);
    h.stats.nonsimple_out_of_profile = internal.nonsimple_out_of_profile;
    // #539: off the pure-EL fragment the saturator is not complete for
    // consistency, and nothing else checks it here, so "no clash found" is all
    // `consistent: true` can mean. `r(a,b)` with `¬r(a,b)` read `consistent: true`
    // with every flag clean. On PureEl the saturator decides consistency, as on
    // the default classify's pure-EL path, modulo #543: `owl:topObjectProperty` is
    // an ordinary role there (`⊤ ⊑ ∃r.D`, `∃owl:topObjectProperty.D ⊑ ⊥` reads
    // consistent). A proved inconsistency is not "undetermined", so the raw stats
    // never carry both (as #564 masks them on every surface).
    if !pure_el && !h.stats.inconsistent {
        h.stats.consistency_undetermined = true;
    }
    Ok(h)
}

/// Internal entry point. Useful for tests that hand-build an
/// [`InternalOntology`].
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_internal(internal: &InternalOntology) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    classify_internal_with_timeout(internal, None)
}

#[allow(clippy::too_many_lines)]
pub(crate) fn classify_internal_with_timeout(
    internal: &InternalOntology,
    per_pair_timeout: Option<std::time::Duration>,
) -> Result<Classification, ReasonError> {
    with_second_try(internal, None, || {
        with_classify_stats(internal, || {
            classify_internal_with_timeout_impl(internal, per_pair_timeout)
        })
    })
}

/// Both drivers collect the same per-call consistency signals, including
/// when the classifier returns early. Also whether the clock cut the pre-check, so that the
/// caller can give it a second try.
pub(crate) fn with_classify_stats(
    internal: &InternalOntology,
    classify: impl FnOnce() -> Result<Classification, ReasonError>,
) -> Result<(Classification, Option<PrecheckCut>), ReasonError> {
    // #792: while waiting for parallel work, a rayon worker can run another
    // classify on the same thread. Restore the caller even on error or unwind.
    struct Saved {
        undetermined: bool,
        trusted: bool,
        report: crate::ConsistencyWedgeReport,
        gaps: (usize, usize),
        cut: Option<PrecheckCut>,
    }
    impl Drop for Saved {
        fn drop(&mut self) {
            crate::CONSISTENCY_UNDETERMINED.set(self.undetermined);
            crate::CONSISTENCY_TRUSTED_WEDGE.set(self.trusted);
            crate::CONSISTENCY_WEDGE_REPORT.set(self.report);
            crate::CONSISTENCY_TRUSTED_GAPS.set(self.gaps);
            PRECHECK_CUT.set(self.cut);
        }
    }
    let _saved = Saved {
        undetermined: crate::take_consistency_undetermined(),
        trusted: crate::take_consistency_trusted_wedge(),
        report: crate::take_consistency_wedge_report(),
        gaps: crate::take_consistency_trusted_gaps(),
        cut: PRECHECK_CUT.take(),
    };
    let _limit = crate::case_split_limit::run();
    let (c, sci) = crate::with_string_check_scope(classify);
    let mut c = c?;
    c.stats.dropped = internal.dropped.clone();
    c.stats.universal_role_ordinary =
        owl_dl_core::top_bottom_roles::universal_role_ordinary(internal);
    c.stats.data_case_split_risk = owl_dl_core::convert::data_case_split_risk(internal);
    c.stats.nonsimple_out_of_profile = internal.nonsimple_out_of_profile;
    c.stats.collapsed_operands = internal.collapsed_operands;
    // #446: a consistency-probe give-up is kept apart from the pre-check routes' flag
    // so that a probe verdict cannot clear a route's give-up.
    // A proven inconsistency is decided, whatever route gave up on the way (#564),
    // as `relies_on_trusted_consistency` is masked below.
    c.stats.consistency_undetermined = (crate::take_consistency_undetermined()
        || c.stats.consistency_probe_gave_up)
        && !c.stats.inconsistent;
    // #918: where data values may need reasoning by cases, the main tableau's model proves
    // no more than the wedge's.
    let needs_cases = c.stats.data_case_split_risk && crate::consistent_needs_cases(internal);
    c.stats.relies_on_trusted_consistency = (crate::take_consistency_trusted_wedge()
        || (needs_cases && !c.stats.consistency_undetermined))
        && !c.stats.inconsistent;
    c.stats.string_check_incomplete = sci;
    let wedge = crate::take_consistency_wedge_report();
    c.stats.wedge_refire_cut |= wedge.refire_cut && !c.stats.inconsistent;
    c.stats.consistency_wedge_stalled = wedge.stalled;
    c.stats.consistency_wedge_merge_churn_stops = wedge.merge_churn_stops;
    c.stats.stalled_wedge_fallback = wedge.fallback;
    c.stats
        .set_consistency_wedge_gaps(crate::take_consistency_trusted_gaps());
    let cut = PRECHECK_CUT.take().filter(|_| !c.stats.inconsistent);
    Ok((c, cut))
}

/// Fold one probe's worker-local [`ClassificationStats`] into the run's
/// aggregate. This list is HAND-MAINTAINED and was previously duplicated
/// inline at the sweep's fold site; a counter absent from it silently reads 0
/// (the #139 `stall_tail_skips` bug shipped exactly that way). Every sweep-style
/// probe site (the defined-sup sweep and the Layer B label-driven pass) folds
/// through THIS function so they cannot drift from one another. The tier walk
/// has its own merge (different worker semantics) — when adding a counter,
/// update BOTH there and here.
fn fold_probe_stats(stats: &mut ClassificationStats, sd: ClassificationStats) {
    stats.saturation_subsumption_hits += sd.saturation_subsumption_hits;
    stats.tableau_subsumption_calls += sd.tableau_subsumption_calls;
    stats.diverged_tail_skips += sd.diverged_tail_skips;
    stats.stall_tail_skips += sd.stall_tail_skips;
    stats.fallthrough_ran += sd.fallthrough_ran;
    stats.fallthrough_subsumed += sd.fallthrough_subsumed;
    stats.fallthrough_notsubsumed += sd.fallthrough_notsubsumed;
    stats.fallthrough_noverdict += sd.fallthrough_noverdict;
    stats.fallthrough_from_diverged += sd.fallthrough_from_diverged;
    stats.fallthrough_subsumed_diverged += sd.fallthrough_subsumed_diverged;
    stats.wedge_refire_cut |= sd.wedge_refire_cut;
    stats.timed_out_pairs += sd.timed_out_pairs;
    stats.recovered_wedge_timeouts += sd.recovered_wedge_timeouts;
    stats.depth_capped_pairs += sd.depth_capped_pairs;
    // Always 0 today (the label sweeps are budgeted): future-proofing, unpinned by construction.
    stats.no_verdict_pairs += sd.no_verdict_pairs;
    stats
        .timed_out_pair_ids
        .extend(sd.timed_out_pair_ids.iter().copied());
    stats.hyper_proven_pairs += sd.hyper_proven_pairs;
    stats.hyper_refuted_pairs += sd.hyper_refuted_pairs;
    stats.hyper_refuted_fast_pairs += sd.hyper_refuted_fast_pairs;
    stats.hyper_refuted_fast_flipped_pairs += sd.hyper_refuted_fast_flipped_pairs;
    stats.counting_verified_pairs += sd.counting_verified_pairs;
    stats.snapshot_replay_used += sd.snapshot_replay_used;
    stats.snapshot_replay_subsumed += sd.snapshot_replay_subsumed;
    stats.snapshot_replay_not_subsumed += sd.snapshot_replay_not_subsumed;
    stats.snapshot_replay_aborts += sd.snapshot_replay_aborts;
    stats.snapshot_cache_falls_through += sd.snapshot_cache_falls_through;
    stats.label_cache_pruned += sd.label_cache_pruned;
    stats.proven_row_pruned += sd.proven_row_pruned;
    stats.tableau_model_pruned += sd.tableau_model_pruned;
    stats.shared_model_pruned += sd.shared_model_pruned;
    stats.label_cache_prunes_verified += sd.label_cache_prunes_verified;
    stats.label_cache_pass_through += sd.label_cache_pass_through;
    stats.label_cache_misses += sd.label_cache_misses;
    for (k, v) in sd.pairs_per_sub {
        *stats.pairs_per_sub.entry(k).or_insert(0) += v;
    }
    for (i, cnt) in sd.wedge_cost_histogram_ms.iter().enumerate() {
        stats.wedge_cost_histogram_ms[i] += cnt;
    }
}

/// The body of [`classify_internal_with_timeout`]. Separated so the wrapper can
/// stamp `stats.dropped` on every return path — this function has several
/// (pure-EL fast path, inconsistency short-circuit, the pairwise loop), and a
/// future one would otherwise silently ship an empty tally.
fn classify_internal_with_timeout_impl(
    internal: &InternalOntology,
    per_pair_timeout: Option<std::time::Duration>,
) -> Result<Classification, ReasonError> {
    // Snapshot the class IRIs before we clone the ontology into each
    // subsumption call. Order is the vocabulary's interning order.
    // `reported` also carries the report-position ↔ `ClassId` bijection —
    // the two are NOT interchangeable (see `ReportedClasses`).
    let reported = ReportedClasses::collect(internal);
    let classes: Vec<String> = reported.iris().to_vec();
    let n = reported.len();
    let index: HashMap<String, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, iri)| (iri.clone(), i))
        .collect();

    // Run the EL saturation engine once up-front. Its closure is
    // *sound* (every entry is a genuine entailment, and every
    // `is_unsatisfiable` flag is a real ⊥) but only complete for the
    // EL fragment of the input — so we use it as a fast positive
    // oracle and fall back to the tableau when the closure has
    // nothing to say.
    let closure = saturate(internal);

    // Sound KB-level inconsistency pre-check (`RUSTDL_CLASSIFY_INCONSISTENCY`,
    // default OFF). Placed BEFORE the fast-path branch so both dispatch arms —
    // the saturation fast path and the hybrid path — are covered by one call
    // site. See `classify_inconsistency_precheck`: it tests that `⊤` is
    // unsatisfiable, NOT that every named class is (the latter is not an
    // inconsistency signal). This is the fix for `classify --json family.ofn`
    // reporting `"consistent": true` where `rustdl consistent` reports
    // `inconsistent`.
    let mut wedge_cache = None;
    if crate::classify_inconsistency_enabled()
        && crate::classify_inconsistency_precheck(internal, &closure, None, &mut wedge_cache)
    {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("classify: KB inconsistent (pre-check)");
        }
        return Ok(classify_inconsistent(
            classes,
            index,
            analyze_fragment(internal),
        ));
    }

    // If the entire ontology fits inside the EL fragment our
    // saturation engine recognises, the closure is *also complete*
    // — saturation's `no` answer is itself the verdict, and we
    // never need the tableau. This is the common case for partonomy
    // ontologies like Galen-EL or the SNOMED core fragment.
    //
    // Phase 2b / Phase D10: also dispatch ontologies in the SATURATOR's
    // complete fragment (EL + role-hierarchy/chains/transitivity +
    // functional/inverse-functional merge — e.g. GALEN, notgalen) to the
    // saturation fast path, skipping the redundant per-pair loop (1.86M
    // wasted pair calls on GALEN per Phase 2a recon). NOTE: this is
    // `saturator_complete_fragment`, NOT clausal-Horn — the saturator has no
    // ∀-rule, so the old `analyze_fragment == Horn` gate silently mis-
    // classified Horn-but-not-EL inputs (∀ + disjointness) and reported
    // complete; see `saturator_complete_fragment`. Gated by
    // RUSTDL_HORN_SHORTCIRCUIT (default ON) for A/B isolation.
    if saturation_fast_path_admits(internal) {
        // Lever 1 admits ABox-bearing ontologies to this fast path, so — like
        // the top-down path — run the sound ABox-driven inconsistency pre-check
        // first (nominal-free ABox is irrelevant to subsumption, but an
        // inconsistent ABox still makes every class unsatisfiable). ABox-free
        // inputs skip it (has_abox_axioms is a microsecond O(n) scan).
        if crate::abox_check_enabled() && has_abox_axioms(internal) {
            // Build ONLY what abox_check reads, reusing the closure the caller
            // already computed — the full `PreparedOntology` built here previously
            // was discarded immediately (this branch either returns
            // `classify_inconsistent` or falls through to `classify_pure_el`, and
            // neither uses it). Measured 0.62 s / 185 MB on `ore_ont_1043`.
            let owned = crate::build_abox_check_inputs(internal);
            let verdict = crate::abox_check::check(&owned.as_inputs(&closure));
            if let crate::abox_check::AboxVerdict::Inconsistent { reason } = &verdict {
                if std::env::var_os("RUSTDL_TRACE").is_some() {
                    eprintln!("abox_check: inconsistent — {reason:?}");
                }
                return Ok(classify_inconsistent(
                    classes,
                    index,
                    analyze_fragment(internal),
                ));
            }
        }
        let data_verify = crate::fast_path_data_count_verify(internal, &closure, None);
        if data_verify == crate::FastPathDataVerify::Inconsistent {
            return Ok(classify_inconsistent(
                classes,
                index,
                analyze_fragment(internal),
            ));
        }
        let mut h = classify_pure_el(
            internal,
            &reported,
            &index,
            &closure,
            analyze_fragment(internal),
        );
        // #688: `saturate` ran unbounded, so its fixpoint is transitive.
        // Not if `RUSTDL_SAT_INVERSE` ran out of time.
        if !closure.inverse_late() {
            h.mark_rows_transitive();
        }
        apply_fast_path_data_verify(&mut h, data_verify);
        return Ok(h);
    }

    // #354: individual equalities the KB forces, added as `SameIndividual` so the
    // classify wedge sees them.
    let derived = crate::derive_nominal_same(internal, wedge_cache, None);
    let prep_internal = if derived.pairs.is_empty() {
        internal.clone()
    } else {
        crate::with_derived_same(internal, &derived.pairs)
    };

    // Prepare the tableau-side pipeline once. Every subsequent
    // tableau query reuses the absorbed TBox, role-side metadata,
    // ABox seed, and pool — only the test concept varies.
    let prepared = PreparedOntology::from_internal(prep_internal)?;

    // First pass: which classes are individually unsatisfiable? An
    // unsat class `C` is `⊑ ⊥` and therefore `⊑ D` for every `D` —
    // record that directly. Saturation's bot-detection flags many of
    // these without ever invoking the tableau; the rest fall back to
    // a per-class satisfiability probe. Probes are independent so
    // they run in parallel via rayon.
    let mut stats = ClassificationStats {
        saturation_inverse_cut: closure.inverse_cut(),
        saturation_inverse_late: closure.inverse_late(),
        fragment: analyze_fragment(internal),
        per_class_safe_count: prepared.per_class_safe_count(),
        per_class_unsafe_count: prepared.per_class_unsafe_count(),
        wedge_hierarchy_blind: wedge_hierarchy_blind(&prepared),
        wedge_clauses_refused: wedge_clauses_refused(&prepared),
        wedge_clauses_deferred: prepared.wedge_clauses_deferred(),
        derived_same: derived.pairs.len(),
        derived_same_undecided: derived.undecided,
        derived_same_candidates: derived.candidates,
        derived_same_probes: derived.probes,
        ..ClassificationStats::default()
    };
    let cut_probes = std::sync::Mutex::new(Vec::new());
    let unsat_probe_results: Result<Vec<(usize, bool, bool)>, ReasonError> =
        crate::par_map_collect(0..n, |i| {
            let class_id = reported.class_id(i);
            if closure.is_unsatisfiable(class_id) {
                Ok((i, false, true))
            } else if let Some(timeout) = unsat_probe_budget(per_pair_timeout) {
                let deadline = Instant::now() + timeout;
                // A timed-out unsat probe defaults to "satisfiable" —
                // sound, since assuming sat can never cause a false
                // subsumption later. But the class may be unsat, so the cut is
                // recorded and flags the result incomplete (#218).
                // #462: `Err(NoVerdict)` on this budgeted probe is the routine
                // depth-cap cut (#288), as in `classify_top_down_internal`; it used
                // to abort this driver through `?`.
                let verdict = match prepared
                    .decide_classify_with_deadline(deadline, move |pool| pool.atomic(class_id))
                {
                    Err(ReasonError::NoVerdict) => None,
                    r => r?,
                };
                if verdict.is_none() {
                    // #475: a stalled probe is the #462 signal; read on this
                    // thread right after the probe.
                    record_cut_probe(&cut_probes, i, crate::last_probe_stalled(), false);
                }
                Ok((i, verdict.unwrap_or(true), false))
            } else {
                // No deadline, but a `RUSTDL_MAX_NODES` trip still yields no
                // verdict; record it like a deadline cut (#218).
                // #462: a deadline-free `NoVerdict` is a cut too, counted apart.
                match prepared.decide_classify_raw(move |pool| pool.atomic(class_id)) {
                    Err(ReasonError::NoVerdict) => {
                        record_cut_probe(&cut_probes, i, true, false);
                        Ok((i, true, false))
                    }
                    r => {
                        let verdict = r?;
                        if verdict.is_none() {
                            record_cut_probe(&cut_probes, i, false, false);
                        }
                        Ok((i, verdict.unwrap_or(true), false))
                    }
                }
            }
        });
    let unsat_probe_results = unsat_probe_results?;
    flag_cut_probes(cut_probes, &mut stats);
    let mut unsatisfiable_idxs: HashSet<usize> = HashSet::new();
    let mut satisfiable: Vec<bool> = vec![false; n];
    for (i, is_sat, used_saturation) in unsat_probe_results {
        if used_saturation {
            stats.saturation_unsat_hits += 1;
        } else {
            stats.tableau_unsat_calls += 1;
        }
        if is_sat {
            satisfiable[i] = true;
        } else {
            unsatisfiable_idxs.insert(i);
        }
    }

    // Second pass: pairwise subsumption. Build the worklist of
    // (i, j) pairs that need a real query (saturation-or-tableau);
    // run them in parallel; reduce into the entailment matrix and
    // stats counters. Skip rows where `i` is unsatisfiable (it
    // subsumes everything trivially — fill the row).
    let mut entailed = EntailmentMatrix::new(n);
    let mut work: Vec<(usize, usize)> = Vec::new();
    for i in 0..n {
        if unsatisfiable_idxs.contains(&i) {
            // Row elided — `Classification::entails` supplies ⊥ ⊑ *.
            continue;
        }
        entailed.insert(i, i);
        for j in 0..n {
            if i == j || unsatisfiable_idxs.contains(&j) {
                continue;
            }
            work.push((i, j));
        }
    }
    let pair_results: Result<Vec<PairResult>, ReasonError> =
        crate::par_map_collect(&work, |&(i, j)| {
            let sub_class = reported.class_id(i);
            let super_class = reported.class_id(j);
            if closure.contains(sub_class, super_class) {
                // (i, j, entailed, used_saturation, timed_out, depth_capped, no_verdict)
                return Ok((i, j, true, true, false, false, false));
            }
            let build = move |pool: &mut ConceptPool| {
                let sub_concept = pool.atomic(sub_class);
                let super_concept = pool.atomic(super_class);
                let not_super = pool.not(super_concept);
                pool.and(vec![sub_concept, not_super])
            };
            match per_pair_timeout {
                None => match prepared.decide_classify(build) {
                    // #462: a deadline-free `NoVerdict`: undecided, counted apart.
                    Err(ReasonError::NoVerdict) => Ok((i, j, false, false, true, false, true)),
                    r => Ok((i, j, !r?, false, false, false, false)),
                },
                Some(timeout) => {
                    // Cooperative deadline: the tableau's search loop
                    // checks `Instant::now()` against this deadline on
                    // every recursion and bails out if exceeded. No
                    // extra threads, no cancellation race — the rayon
                    // worker stays bound to this single decide call.
                    let deadline = Instant::now() + timeout;
                    // #462: `Err(NoVerdict)` on this budgeted probe is the routine
                    // depth-cap cut (#288); it used to abort this driver. #475: a
                    // stalled probe is counted in `no_verdict_pairs` instead (the
                    // two thread-locals are exclusive and false on `Ok(None)`).
                    match prepared.decide_classify_with_deadline(deadline, build) {
                        Ok(Some(sat)) => Ok((i, j, !sat, false, false, false, false)),
                        Ok(None) | Err(ReasonError::NoVerdict) => Ok((
                            i,
                            j,
                            false,
                            false,
                            true,
                            crate::last_probe_depth_capped(),
                            crate::last_probe_stalled(),
                        )),
                        Err(other) => Err(other),
                    }
                }
            }
        });
    for (i, j, is_entailed, used_saturation, timed_out, depth_capped, no_verdict) in pair_results? {
        if timed_out {
            stats.timed_out_pairs += 1;
            stats.depth_capped_pairs += usize::from(depth_capped);
            stats.no_verdict_pairs += usize::from(no_verdict);
            stats.timed_out_pair_ids.push((
                u32::try_from(i).expect("class index fits in u32"),
                u32::try_from(j).expect("class index fits in u32"),
            ));
            // Sound under-approximation: default to "not subsumed".
            // Do not credit either engine — neither produced a verdict.
            continue;
        }
        if used_saturation {
            stats.saturation_subsumption_hits += 1;
        } else {
            stats.tableau_subsumption_calls += 1;
        }
        if is_entailed {
            entailed.insert(i, j);
        }
    }
    let _ = satisfiable; // currently informational only
    if probe_says_inconsistent(
        internal,
        &prepared,
        &reported,
        &unsatisfiable_idxs,
        n,
        &mut stats,
        false,
        probe_budget(),
    ) {
        let mut result = classify_inconsistent(classes, index, stats.fragment);
        if stats.wedge_rechecked > 0 {
            stats.inconsistent = true;
            result.stats = stats;
        }
        return Ok(result);
    }
    apply_test_cuts(&mut entailed, &mut stats, &classes, &unsatisfiable_idxs);
    stats.wedge_refire_cut |= prepared.wedge_refire_cut();
    stats.wedge_merge_churn_stops = prepared.wedge_merge_churn_stops();
    read_wedge_abox_blind(&mut stats, &prepared);
    read_invalid_models(&mut stats, &prepared);
    read_tbox_individuals_unseeded(&mut stats, &prepared);
    let mut c = Classification {
        classes,
        index,
        entailed,
        unsatisfiable_idxs,
        stats,
        direct_index: std::sync::OnceLock::new(),
        skip_covered_supers: false,
    };
    c.finish_hierarchy(internal, &reported, &prepared, None);
    Ok(c)
}

/// #162: does this (possibly partial) closure carry anything a caller could use?
///
/// An aborted saturation can leave a closure with no derived edge at all. Reading
/// that off as "the answer" means paying the full prep wall and returning **0 rows**
/// — while a SMALLER budget, which `prep_bounding_active` judges already-blown and
/// so runs prep unbounded, returns the COMPLETE answer. That is the non-monotone
/// dead zone in #162: `ore_ont_1043` at 700 ms returned 0 where 500 ms and 800 ms
/// both returned all 30 607.
///
/// `prep_bounding_active`'s doc claims the bounded path is "never worse than the
/// unbounded one". That holds when the budget is clearly blown and when it is
/// ample; it fails in between, which is exactly the window this detects.
/// Test-only window onto [`closure_yields_something`]: saturates `internal`
/// fully and applies the predicate, so `prep_empty_retry.rs` can pin the
/// reported-vs-synthetic discrimination without reproducing the (load-wandering)
/// #162 dead zone. Not part of the public API surface.
#[doc(hidden)]
pub fn closure_yields_something_for_test(internal: &owl_dl_core::InternalOntology) -> bool {
    let reported = ReportedClasses::collect(internal);
    let closure = saturate(internal);
    closure_yields_something(&reported, &closure)
}

fn closure_yields_something(
    reported: &ReportedClasses,
    closure: &owl_dl_saturation::Subsumers,
) -> bool {
    // REPORTED → REPORTED edges only, because that is all the read-off emits.
    // The first version of this predicate used `subsumers_count(c) > 1`, which
    // counts SYNTHETIC subsumers (Tseitin markers, DKeys) too — and an aborted
    // early-phase closure is full of exactly those. It therefore answered
    // "yields something" on closures whose read-off printed 0 rows, and the
    // retry never fired: the statistical hunt read base zeros 6/20 vs fixed
    // zeros 19/40 with 0 rescues. A usable answer is a non-reflexive edge
    // between two classes the caller will actually see, or a reported unsat.
    (0..reported.iris().len()).any(|i| {
        let c = reported.class_id(i);
        closure.is_unsatisfiable(c)
            || closure
                .subsumers_of(c)
                .into_iter()
                .any(|sup| sup != c && reported.report_pos(sup).is_some())
    })
}

/// Degrade to the EL closure read-off because the global wall-clock budget
/// expired during a PREPARATION phase (`RUSTDL_PREP_DEADLINE`; `phase` names
/// which one, for `RUSTDL_TRACE`).
///
/// **Sound under-approximation, explicitly flagged incomplete.** The partial
/// closure holds only entailed subsumptions, so the hierarchy can MISS but never
/// gain an edge — the `RUSTDL_MAX_NODES` → `NodeCap` → `Ok(None)` precedent
/// applied to the build instead of the search. Three signals fire so no caller
/// can mistake this for a complete answer:
///
/// * `stats.prep_timed_out = true` (programmatic, unambiguous);
/// * `timed_out_pairs` is bumped, which is what `classify --json` maps to
///   `"incomplete": true` and what `completeness_guaranteed()` reads;
/// * `fragment` is forced to `OutOfFragment` — the conservative value. It is NOT
///   `analyze_fragment(internal)`: that clausifies the entire ontology, which is
///   exactly the sort of unbudgeted work this path exists to avoid, and a
///   `PureEl`/`Horn` verdict here would claim a completeness we just abandoned.
fn classify_prep_timeout(
    internal: &InternalOntology,
    reported: &ReportedClasses,
    index: &HashMap<String, usize>,
    closure: &owl_dl_saturation::Subsumers,
    phase: &str,
) -> Classification {
    if std::env::var_os("RUSTDL_TRACE").is_some() {
        eprintln!("classify: prep deadline expired in {phase} — partial EL closure returned");
    }
    let mut h = classify_pure_el(
        internal,
        reported,
        index,
        closure,
        FragmentClassification::OutOfFragment,
    );
    h.stats.prep_timed_out = true;
    // This path returns BEFORE the inconsistency pre-check, and the closure-level
    // `⊤`-unsat test above ran on a PARTIAL closure, so a consistent-looking
    // result is unexamined, not determined (#228 review). Marked through the
    // thread-local because the classify drivers overwrite the stats field from it.
    if crate::classify_inconsistency_enabled() && !h.stats.inconsistent {
        crate::mark_consistency_undetermined();
    }
    // Invariant kept by every other timeout site: +1 count, +1 id (so
    // `undecided_pairs()` stays index-safe). With no classes there is no id to
    // record; the count alone still drives the `incomplete` signal.
    h.stats.timed_out_pairs += 1;
    if !reported.iris().is_empty() {
        h.stats.timed_out_pair_ids.push((0, 0));
    }
    // A PARTIAL saturation (abandoned mid-worklist) is not transitive, unlike the
    // complete EL fixpoint this read-off was written for (#448).
    h.close_matrix();
    h
}

/// Fast-path classifier for ontologies that lie entirely inside our
/// EL saturation fragment. The closure is then *complete* — both
/// subsumption and unsatisfiability decisions reduce to closure
/// lookups, with no tableau calls. Sets `stats.pure_el_mode = true`.
///
/// `fragment` is passed in rather than computed here: [`analyze_fragment`]
/// clausifies the whole ontology, and the `RUSTDL_PREP_DEADLINE` degradation
/// path (which reuses this read-off for a PARTIAL closure) must not pay that
/// cost after its budget has already expired — it supplies the conservative
/// [`FragmentClassification::OutOfFragment`] instead.
fn classify_pure_el(
    internal: &InternalOntology,
    reported: &ReportedClasses,
    index: &HashMap<String, usize>,
    closure: &owl_dl_saturation::Subsumers,
    fragment: FragmentClassification,
) -> Classification {
    let n = reported.len();
    let mut stats = ClassificationStats {
        pure_el_mode: true,
        saturation_inverse_cut: closure.inverse_cut(),
        saturation_inverse_late: closure.inverse_late(),
        fragment,
        ..ClassificationStats::default()
    };

    // Flag KB-level inconsistency so that `classify --json` emits
    // `"consistent": false` and consumers agree with `rustdl consistent` and
    // `rustdl diagnose`.  Two complementary signals from the saturator:
    //
    // 1. `globally_inconsistent()` — set when the KB contains a syntactic
    //    `SubClassOf(owl:Thing, owl:Nothing)` (`⊤ ⊑ ⊥`) axiom.
    //
    // 2. `top_is_unsat()` — set when a named class `C` declared as a
    //    `⊤`-subsumer (i.e. `SubClassOf(owl:Thing, C)`) ended up unsatisfiable
    //    after saturation.  Covers the derived case such as `{⊤ ⊑ E, E ⊑ ⊥}`,
    //    and (#445) the ⊤ key of a non-atomic `⊤ ⊑ D`: `{⊤ ⊑ ∃r.B, B ⊑ ⊥}`.
    //    Crucially it does NOT fire for `{A ⊑ ⊥, B ⊑ ⊥}` (consistent KB with
    //    every user class empty but no `⊤ ⊑ …` axiom), avoiding a false positive.
    //    Since #307 it is also set by an unsatisfiable nominal stand-in: an
    //    individual exists in every model, so `{a} ⊑ ⊥` is inconsistent.
    //    See `Subsumers::top_is_unsat` for the full soundness argument.
    if closure.globally_inconsistent() || closure.top_is_unsat() {
        stats.inconsistent = true;
    }

    // Pass 1 — identify unsatisfiable classes (O(n) closure lookups).
    //
    // MUST go through `Subsumers::is_unsatisfiable`, which takes a `ClassId`.
    // The raw `Subsumers::unsatisfiable_bitset()` is CLASS-ID indexed ("bit `i`
    // set iff `class_i ⊑ ⊥`"), so probing it with a report position `i` made a
    // satisfiable class inherit a neighbour's `⊥` flag — and because
    // `Classification::entails` short-circuits on `unsatisfiable_idxs` to
    // supply `⊥ ⊑ *`, that one mis-indexed bit turned EVERY pair involving the
    // class into a false positive (and `unsatisfiable_classes()` named the
    // wrong class). See `tests/dkey_id_aliasing.rs::UNSAT_BODY`. This is the
    // same report-position/`ClassId` conflation as the rest of this file, but
    // spelled with no cast at all — which is why the source-level guard in that
    // test file did not see it.
    let mut unsatisfiable_idxs: HashSet<usize> = HashSet::new();
    // An inconsistent KB entails `C ⊑ ⊥` for every `C`, as `classify_inconsistent` reports
    // it. When `⊤` itself is unsat the closure already says so for every class; an unsat
    // nominal stand-in (#307) does not, so it is applied here.
    let every_class_unsat = stats.inconsistent;
    for i in 0..n {
        if every_class_unsat || closure.is_unsatisfiable(reported.class_id(i)) {
            unsatisfiable_idxs.insert(i);
            stats.saturation_unsat_hits += 1;
        }
    }

    // Pass 2 — build the entailed rows in one pass over the closure.
    // For an unsat class i: row ELIDED (`Classification::entails`
    //   supplies ⊥ ⊑ * — no per-row O(n) fill; on the ORE giants a
    //   single dense unsat row would be n bits).
    // For a sat class i: copy the closure row for i, restricted to [0,n),
    //   skipping unsat j (unsat classes are ⊑ ⊥, not ⊒ others — the
    //   `entails` invariant), plus the reflexive entry i. Count
    //   non-reflexive, non-unsat-j hits as saturation_subsumption_hits,
    //   matching the original counter semantics.
    let mut entailed = EntailmentMatrix::new(n);
    for i in 0..n {
        let class_id = reported.class_id(i);
        if unsatisfiable_idxs.contains(&i) {
            continue; // row elided
        }
        entailed.insert(i, i); // reflexive
        // `subsumers_of` is ascending by id, so once we pass the end of the
        // class vocabulary every remaining id is a Tseitin / existential-marker
        // synthetic and we can stop. Within the vocabulary a DKey id may sit
        // ANYWHERE (including below user classes), so DKeys are skipped
        // individually via `report_pos` — never by an id-vs-`n` comparison.
        for j_id in closure.subsumers_of(class_id) {
            if reported.beyond_vocabulary(j_id) {
                break; // synthetic Tseitin id — outside the class vocabulary
            }
            let Some(j) = reported.report_pos(j_id) else {
                continue; // DKey filler class — never reported
            };
            if j == i || unsatisfiable_idxs.contains(&j) {
                continue; // reflexive already set; unsat-j skipped per original
            }
            entailed.insert(i, j);
            stats.saturation_subsumption_hits += 1;
        }
    }
    let _ = internal; // closure was built from this; nothing more to read
    Classification {
        classes: reported.iris().to_vec(),
        index: index.clone(),
        entailed,
        unsatisfiable_idxs,
        stats,
        direct_index: std::sync::OnceLock::new(),
        skip_covered_supers: false,
    }
}

/// The consistency probe's budget, `RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS` (a
/// parameter of [`probe_says_inconsistent`] so a unit test can vary it without the
/// environment).
fn probe_budget() -> std::time::Duration {
    std::time::Duration::from_millis(crate::classify_consistency_probe_ms())
}

/// Gated wedge-consistency probe for the classify path
/// (`RUSTDL_CLASSIFY_CONSISTENCY_PROBE`, **default ON** — `=0` reverts).
///
/// ON by house convention (see [`crate::classify_consistency_probe_enabled`],
/// which uses the default-ON idiom `is_none_or(|v| v != "0")`): a confidently
/// WRONG consistency verdict is worse than a slow one, so this is not opt-in.
/// Until 2026-08-21 this line read "default OFF" — a stale doc that invited
/// readers to conclude that defects on this path could not reach them.
///
/// classify's inconsistency detection misses the wedge-consistency route
/// `is_consistent` uses. Over all 1,920 ORE ontologies (2026-08-08),
/// `is_consistent` finds **43** inconsistent while classify reports
/// `consistent = true` on **2** — `ore_ont_16372` and `ore_ont_7610`. Wrong
/// answers, both caught by the wedge in under 0.4 s.
///
/// **The gate is what makes this affordable.** Unconditionally, running the check
/// costs a mean of **5.1 s** on consistent ontologies (60 sampled: 16 over 1 s,
/// max 30 s) — the documented dead-end. But an inconsistent KB makes `⊤` unsat
/// and therefore EVERY class unsat, so **zero unsatisfiable classes implies
/// consistent** and needs no probe. Measured, that admits **1 of 60** (~1.6%), so
/// the probe runs on ~31 of 1,920 ontologies.
///
/// **Sound.** Skipping preserves today's behaviour exactly, so the gate can only
/// fail to fix, never break — it is a heuristic for *when to look*, not a claim,
/// since classify's own per-class unsat detection is incomplete. A positive
/// verdict is a wedge `Unsat`, which `is_consistent` already trusts as a real
/// inconsistency on the same justification.
// The budget is a parameter (not read from the env here) so a unit test can vary it
// without touching the process environment; that takes the count to eight.
#[allow(clippy::too_many_arguments)]
fn probe_says_inconsistent(
    internal: &InternalOntology,
    prepared: &PreparedOntology,
    reported: &ReportedClasses,
    unsatisfiable_idxs: &HashSet<usize>,
    n_classes: usize,
    stats: &mut ClassificationStats,
    extra_admission: bool,
    budget: std::time::Duration,
) -> bool {
    if !crate::classify_consistency_probe_enabled() || stats.inconsistent {
        return false;
    }
    // ADMISSION. Normally: at least one class proved unsatisfiable (layers 1-3 have
    // something to go on). Additionally, under
    // `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE`: an INCOMPLETE run where an empty unsat
    // set means "we did not look long enough", not "there is nothing". Conflating
    // those two states is what makes the verdict budget-sensitive — see
    // `classify_probe_on_incomplete`. That is any cut on an `ABox`-bearing run, and
    // (#466) a cut unsat probe on any run: "zero unsat classes ⇒ consistent" needs
    // every class's satisfiability decided. A `TBox`-only KB with cut unsat probes
    // was reported `consistent: true` with `consistency_undetermined: false`. A cut
    // subsumption pair hides no such evidence, so it does not admit a `TBox`-only run.
    let incomplete_evidence = crate::classify_probe_on_incomplete()
        && stats.timed_out_pairs > 0
        && (has_abox_axioms(internal) || stats.cut_unsat_probes > 0);
    // `extra_admission` is the #128 early-exit arm: at the pre-walk call site
    // `unsatisfiable_idxs` is still empty (the unsat classes are found BY the walk)
    // and `timed_out_pairs` counts only cut unsat probes (#218), so absent those
    // BOTH standing admissions reject and the
    // probe returns before doing any work. The caller supplies its own evidence
    // there — a large `NoVerdict` share of the label cache, the same "did not look
    // long enough" species `incomplete_evidence` already admits on. Always `false` at
    // the post-walk call site, which therefore behaves exactly as before.
    // #344: an ontology that counts data values gets the probe whatever the unsat
    // set says, since the wedge's `Sat` (the cheap layer 2) does not count them.
    // A layer-3 give-up keeps the old answer, as everywhere else in this probe.
    // #918: a check for reasoning by cases is needed only while consistency rests on the
    // wedge's `Sat`.
    let split = prepared.wedge_sat_only_case_split() && crate::consistency_trusted_wedge_marked();
    let counting = split || prepared.wedge_data_check == crate::WedgeDataCheck::Count;
    if unsatisfiable_idxs.is_empty() && !incomplete_evidence && !extra_admission && !counting {
        return false;
    }
    // (1) ASSERTED INSTANCE OF AN UNSATISFIABLE CLASS ⟹ inconsistent.
    //
    // `abox_check`'s P1 already tests this, but against the SATURATOR CLOSURE
    // (`closure.is_unsatisfiable`). classify's own `unsatisfiable_idxs` is strictly
    // richer — it also holds classes proved unsat by the wedge/tableau — so the same
    // sound rule catches strictly more here. Measured on `ore_ont_16372` (inconsistent
    // per Konclude AND HermiT): the closure knows 0 of its 7 asserted types are unsat,
    // while the full unsat set contains all 7.
    //
    // Sound and exact, not a heuristic: a `ClassAssertion(C, a)` with `C`
    // unsatisfiable has no model. No probe, no budget, no engine call — it reads a set
    // classify has already computed.
    //
    // WHY `c.index()` AND NOT A REPORT POSITION (2026-08-21 — do not "fix" this).
    // `unsatisfiable_idxs` is NAMED as if it held report positions (indices into
    // `classes`), and its CONSUMERS on `Classification` read it that way. But all
    // three producers actually store the RAW `ClassId`: each inserts `i` after
    // deciding satisfiability of `ClassId::new(i)` — see the `class_id` bindings in
    // the two tableau unsat probes, and `closure.unsatisfiable_bitset()` (a
    // `ClassId`-indexed bitset) in `classify_pure_el`. So the set is really
    // `{ i in 0..n : ClassId(i) is unsatisfiable }`.
    //
    // `reportable_class_iris` FILTERS OUT `urn:rustdl-dkey:` IRIs, so once a DKey is
    // interned below a user class the two spaces diverge and that naming is a lie.
    // Against the producers' actual semantics, `c.index()` is the correct probe:
    // `c.index() ∈ unsatisfiable_idxs` ⟺ `c.index() < n` and `ClassId(c.index())`
    // — i.e. `c` ITSELF — is unsatisfiable. Sound; the `< n` clip can only miss.
    //
    // Rewriting this to a report position (`index[class_iri(c)]`) would compare a
    // position against a set of raw ids and INTRODUCE the maximal false positive: a
    // consistent KB declared inconsistent, making every pair vacuously entailed.
    // `classify_dkey_alias_consistency.rs` is the canary; it goes RED under exactly
    // that edit. The real defect is the producers' misnamed index space (tracked on
    // `fix/dkey-id-aliasing-on-main`, which introduces a `ReportedClasses` type
    // owning the bijection) — fix BOTH ends together or neither.
    for ax in &internal.axioms {
        if let owl_dl_core::Axiom::ClassAssertion { class, .. } = ax
            && let owl_dl_core::ir::ConceptExpr::Atomic(c) = internal.concepts.get(*class)
            && reported
                .report_pos(*c)
                .is_some_and(|pos| unsatisfiable_idxs.contains(&pos))
        {
            return true;
        }
    }
    // UNSAT-FRACTION GATE for the expensive layers (2026-08-09).
    //
    // The `unsatisfiable_idxs.is_empty()` gate above is sound but too weak: it admits
    // a HUGE ABox-bearing ontology on the strength of ONE unsatisfiable class, and the
    // `⊤` probe's cost scales with the ABox, not with the unsat count. A
    // 1,920-ontology sweep at a 1000 ms budget took exactly that shape to `dnf`:
    //
    // | ontology | classes | unsat | ABox | fraction |
    // |---|---|---|---|---|
    // | `ore_ont_14881` | 20,485 | 1 | 98,536 | 0.005% |
    // | `ore_ont_6108` | 19,145 | 1 | 86,099 | 0.005% |
    // | `ore_ont_7416` | 17,295 | 1 | 83,567 | 0.006% |
    // | `ore_ont_7803` | 18,672 | 1 | 89,323 | 0.005% |
    // | `ore_ont_1966` | 20,514 | 13 | 84,424 | 0.063% |
    //
    // against the two ontologies that need the probe: `ore_ont_16372` at **0.403%**
    // and `ore_ont_7610` at **100%**. The threshold sits in that measured ~6× gap.
    //
    // The rationale is semantic, not curve-fitting: an inconsistent KB makes `⊤`
    // unsatisfiable and therefore EVERY class unsatisfiable, so 1-in-20,000 is
    // evidence of a satisfiable ontology with one modelling error, while a
    // meaningful fraction is evidence of inconsistency. Note the threshold must stay
    // LOW — `16372` is genuinely inconsistent yet shows only 0.403%, because
    // classify's own per-class unsat detection is incomplete. Anything like "50% of
    // classes" would miss it.
    //
    // Sound in the same sense as the outer gate: skipping preserves today's
    // behaviour, so this can only fail to fix, never break.
    let min_permille = crate::classify_probe_min_frac_permille();
    let min_permille = usize::try_from(min_permille).unwrap_or(usize::MAX);
    // `incomplete_evidence` bypasses it as well: on an incomplete run the count is
    // budget-truncated, so a small fraction is not evidence of consistency. Since #466
    // that includes a `TBox`-only run with a cut unsat probe and a few unsat classes.
    // `extra_admission` bypasses this minimum-fraction guard for the same reason it
    // bypasses the admission above: at the #128 pre-walk call site
    // `unsatisfiable_idxs` is empty, so the guard would reject on a count that has
    // not been computed yet rather than on one that came back small.
    if !incomplete_evidence
        && !extra_admission
        && !counting
        && unsatisfiable_idxs.len() * 1000 < n_classes.max(1) * min_permille
    {
        return false;
    }
    // Past every admission test: layers 2-3 are about to run.
    stats.consistency_probe_admitted = true;
    // (2) Wedge consistency route — the cheap one `is_consistent` tries first.
    // #918: not again where the pre-check's `Sat` is all there is to check.
    let mut verdict =
        if split && unsatisfiable_idxs.is_empty() && !incomplete_evidence && !extra_admission {
            Some(owl_dl_tableau::hyper::HyperResult::Sat)
        } else {
            prepared.consistency_wedge(Some(std::time::Instant::now() + budget))
        };
    // A short probe may stall before reproducing the precheck's candidate.
    // Keep the fresh search (a clash wins), then spend the usual layer-3
    // budget on #661. Trusting an earlier candidate cannot settle this probe.
    if !counting
        && verdict == Some(owl_dl_tableau::hyper::HyperResult::Stalled)
        && prepared
            .consistency
            .as_ref()
            .is_some_and(|c| c.retry_candidate.get().is_some())
    {
        let verified = prepared.block_verify(Some(std::time::Instant::now() + budget));
        if verified.is_none() {
            stats.consistency_probe_gave_up = true;
            if prepared.consistency_left_open() {
                return false;
            }
            crate::mark_consistency_trusted_wedge();
            crate::note_consistency_trusted_gaps(prepared.consistency_wedge_gaps());
            return false;
        }
        verdict = Some(if verified == Some(false) {
            owl_dl_tableau::hyper::HyperResult::Unsat
        } else {
            owl_dl_tableau::hyper::HyperResult::Sat
        });
    }
    match verdict {
        Some(owl_dl_tableau::hyper::HyperResult::Unsat) => {
            stats.consistency_probe_gave_up = false;
            return true;
        }
        // #429: an unverified wedge model; classify's "consistent" rests on it. A
        // counting `Sat` is not relied on (layer 3 decides), so it marks nothing.
        // #661: unless the main tableau decided it (a wedge graph with a non-equality
        // block); then nothing rests on the wedge, as after layer 3's model.
        Some(owl_dl_tableau::hyper::HyperResult::Sat) if !counting => {
            // #896: neither the wedge nor the main tableau decided.
            if prepared.consistency_left_open() {
                stats.consistency_probe_gave_up = true;
                return false;
            }
            if prepared.block_verified_consistent() {
                crate::clear_consistency_trusted_wedge();
            } else {
                crate::mark_consistency_trusted_wedge();
                crate::note_consistency_trusted_gaps(prepared.consistency_wedge_gaps());
            }
            stats.consistency_probe_gave_up = false;
            return false;
        }
        _ => {}
    }
    // (3) ONE BOUNDED `⊤`-satisfiability probe, mirroring `is_consistent`'s
    // fall-through after a wedge `Stalled`. `ore_ont_16372` needs exactly this: its
    // wedge stalls, and this is what decides it (in 0.36 s there).
    //
    // A bounded global `decide(Top)` on the classify path is recorded elsewhere as a
    // dead-end because it hung on CONSISTENT ontologies. Two things differ here: it
    // runs only behind the `unsatisfiable_idxs` gate (~1.6% of ontologies), and it is
    // deadline-bounded, so a timeout costs at most the budget.
    //
    // NOTE this replaces an earlier, WRONG mechanism: verifying every
    // asserted-instance class through the main tableau. That is `k` UNBOUNDED probes
    // — 58 of them on `wine` — and it made the FP=0 net run 8h47m at 32 cores without
    // finishing. One bounded probe is the affordable shape.
    //
    // Sound: `Some(false)` is a real `⊤`-unsatisfiability. A timeout yields `None` ⇒
    // no verdict ⇒ today's behaviour, which is the trusted direction.
    //
    // #918: the check for reasoning by cases has the limit `consistent` gives it, so that
    // the two agree.
    let decided = if split && verdict == Some(owl_dl_tableau::hyper::HyperResult::Sat) {
        let hard = prepared.consistency.as_ref().and_then(|c| c.hard_deadline);
        crate::case_split_limit::within(hard, |until| prepared.decide_consistency(Some(until)))
    } else {
        prepared.decide_consistency(Some(std::time::Instant::now() + budget))
    };
    match decided {
        Ok(Some(false)) => {
            stats.consistency_probe_gave_up = false;
            true
        }
        // #429: a main-tableau model: consistency is verified, so nothing rests on
        // a wedge `Sat` the pre-check may have trusted. (It does not clear a
        // pre-check route's give-up, which the drivers keep separately: a
        // deliberate asymmetry with the trusted-wedge flag, recorded on #446.)
        // Unless its `Sat` is no proven model: then a wedge `Sat` stays trusted.
        Ok(Some(true)) => {
            if verdict != Some(owl_dl_tableau::hyper::HyperResult::Sat)
                || prepared.main_tableau_sat_is_model()
            {
                crate::clear_consistency_trusted_wedge();
            } else {
                crate::mark_consistency_trusted_wedge();
                crate::note_consistency_trusted_gaps(prepared.consistency_wedge_gaps());
            }
            stats.consistency_probe_gave_up = false;
            false
        }
        // #446: no verdict. A cut (`Ok(None)`: the budget, the node cap or early
        // abandon) or the search's depth limit (`Err(NoVerdict)`, the only error
        // `decide_consistency` returns). The answer stays "consistent", which is
        // only "no clash found", so the drivers report it as undetermined. Not
        // propagated: classify answers either way.
        Ok(None) | Err(_) => {
            if std::env::var_os("RUSTDL_TRACE").is_some() {
                eprintln!("classify consistency probe: gave up (layer 3 reached no verdict)");
            }
            // #918: the wedge's `Sat` is then trusted as without the check for cases (#661
            // does the same), unless #896 found that it is no model.
            if split
                && verdict == Some(owl_dl_tableau::hyper::HyperResult::Sat)
                && !prepared.consistency_left_open()
            {
                crate::mark_consistency_trusted_wedge();
                crate::note_consistency_trusted_gaps(prepared.consistency_wedge_gaps());
                stats.consistency_probe_gave_up = false;
                return false;
            }
            stats.consistency_probe_gave_up = true;
            false
        }
    }
}

/// #730: what the saturation fast path's data-count check means for the result it
/// returns when the ontology stays consistent. A model means consistency no longer
/// rests on the wedge; a give-up keeps the wedge's answer and is reported as
/// `consistency_undetermined`, as the full path's probe reports its own give-up.
fn apply_fast_path_data_verify(h: &mut Classification, verdict: crate::FastPathDataVerify) {
    match verdict {
        crate::FastPathDataVerify::Consistent => crate::clear_consistency_trusted_wedge(),
        crate::FastPathDataVerify::GaveUp => h.stats.consistency_probe_gave_up = true,
        crate::FastPathDataVerify::NotRun
        | crate::FastPathDataVerify::Trusted
        | crate::FastPathDataVerify::Inconsistent => {}
    }
}

/// Build a `Classification` representing an inconsistent ontology:
/// every class is unsatisfiable and therefore a subclass of every
/// other class (the trivial entailment under inconsistency). Mirrors
/// Konclude's behaviour. Used when the `ABox` consistency pre-check
/// fires.
fn classify_inconsistent(
    classes: Vec<String>,
    index: HashMap<String, usize>,
    fragment: FragmentClassification,
) -> Classification {
    let n = classes.len();
    // Every class is unsatisfiable, so every row is elided —
    // `Classification::entails` short-circuits each subject to `true`
    // (the old dense `insert_range(..n)` fill, without materializing
    // n×n bits).
    let entailed = EntailmentMatrix::new(n);
    let unsatisfiable_idxs: HashSet<usize> = (0..n).collect();
    let stats = ClassificationStats {
        inconsistent: true,
        fragment,
        ..ClassificationStats::default()
    };
    Classification {
        classes,
        index,
        entailed,
        unsatisfiable_idxs,
        stats,
        direct_index: std::sync::OnceLock::new(),
        skip_covered_supers: false,
    }
}

/// #840, #108: the saturator folds ranges into syntactically nested
/// existentials. A chain assembled across separate GCIs need never form
/// that key. Require every effective head range on the last leg as well,
/// where ordinary range propagation can reach the same witness.
///
/// Compute a sufficient proof by propagating each range down signed simple
/// inclusions. Never propagate down a chain: its last edge in isolation
/// need not satisfy the head range. Converted long chains are checked one
/// link at a time. Transitivity alone trivially satisfies the condition.
/// Inverse and symmetric declarations, flipped roles and domains on
/// inverse roles are handled defensively. The two fragment gates already
/// exclude the uses that could affect this test today.
fn has_uncovered_chain_range(internal: &InternalOntology) -> bool {
    if !internal.axioms.iter().any(|ax| {
        matches!(
            ax,
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(_),
                ..
            }
        )
    }) {
        return false;
    }
    let mut subs: HashMap<Role, Vec<Role>> = HashMap::new();
    let mut include = |sub: Role, sup: Role| {
        subs.entry(sup).or_default().push(sub);
        subs.entry(sup.flip()).or_default().push(sub.flip());
    };
    let mut pending = Vec::new();
    let mut chains = Vec::new();
    for ax in &internal.axioms {
        match ax {
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(parts),
                sup,
            } => {
                if let Some(last) = parts.last() {
                    chains.push((*sup, *last));
                }
            }
            Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(sub),
                sup,
            } => include(*sub, *sup),
            Axiom::EquivalentObjectProperties(roles) => {
                for pair in roles.windows(2) {
                    include(pair[0], pair[1]);
                    include(pair[1], pair[0]);
                }
            }
            Axiom::InverseObjectProperties(a, b) => {
                include(*a, b.flip());
                include(b.flip(), *a);
            }
            Axiom::SymmetricRole(r) => include(*r, r.flip()),
            Axiom::ObjectPropertyRange { role, range }
                if !matches!(internal.concepts.get(*range), ConceptExpr::Top) =>
            {
                pending.push((*role, *range));
            }
            // A domain is a range in the reverse direction.
            Axiom::ObjectPropertyDomain { role, domain }
                if !matches!(internal.concepts.get(*domain), ConceptExpr::Top) =>
            {
                pending.push((role.flip(), *domain));
            }
            _ => {}
        }
    }
    let mut ranges: HashMap<Role, HashSet<ConceptId>> = HashMap::new();
    while let Some((role, range)) = pending.pop() {
        if ranges.entry(role).or_default().insert(range)
            && let Some(children) = subs.get(&role)
        {
            pending.extend(children.iter().map(|&child| (child, range)));
        }
    }
    chains.into_iter().any(|(head, last)| {
        ranges.get(&head).is_some_and(|required| {
            !ranges
                .get(&last)
                .is_some_and(|known| required.is_subset(known))
        })
    })
}

/// SET-level rejections shared by BOTH fragment gates ([`is_pure_el_impl`] and
/// [`saturator_complete_fragment_impl`]), which every surface that trusts the
/// saturator (classify, realize, instance queries, per-pair) reads through:
/// - #840: chain ranges may escape the saturator's pair-keyed fold, a
///   property the per-axiom loops cannot see;
/// - #590: `DKey`s that tell the two IEEE zeros apart need case splits the saturator
///   does not make (`∃d.[0, 0]` is `∃d.{+0} ⊔ ∃d.{-0}`).
/// - #692: a restriction on a non-simple role outside OWL 2 DL (counted by conversion in
///   `nonsimple_out_of_profile`, `Functional` and `InverseFunctional` included) while the
///   saturator skips its merge there (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`): the saturator
///   alone would miss what the merge derives, so the tableau and the wedge must run.
fn fragment_rejects_set_level(internal: &InternalOntology) -> bool {
    has_uncovered_chain_range(internal)
        || owl_dl_core::convert::has_signed_zero_split(internal)
        || nonsimple_merge_skipped(internal)
}

/// #692: the saturator skips a merge this ontology may need (see
/// [`fragment_rejects_set_level`]).
pub(crate) fn nonsimple_merge_skipped(internal: &InternalOntology) -> bool {
    internal.nonsimple_out_of_profile > 0 && owl_dl_saturation::func_merge_simple_only_enabled()
}

pub(crate) fn is_pure_el(internal: &InternalOntology) -> bool {
    is_pure_el_impl(internal, false)
}

/// Backing check for [`is_pure_el`]. `skip_abox` ⟹ ignore `ABox` assertion
/// axioms — Lever 1: a nominal-free `ABox` is irrelevant to class subsumption,
/// so an EL `TBox` carrying a big `ABox` is still classified completely by the
/// saturation fast path.
fn is_pure_el_impl(internal: &InternalOntology, skip_abox: bool) -> bool {
    if fragment_rejects_set_level(internal) {
        return false;
    }
    let bare = BareRoleDecls::analyze(internal);
    internal
        .axioms
        .iter()
        .filter(|ax| !(skip_abox && is_abox_axiom(ax)))
        .all(|ax| is_el_axiom(ax, &internal.concepts, &bare))
}

/// Which `SymmetricObjectProperty` / `InverseObjectProperties` declarations the
/// fragment gates may admit without breaking the "gate ⟹ saturator complete"
/// contract (`RUSTDL_FRAGMENT_BARE_DECL`, **default ON** since 0.4.7; `=0` reverts).
///
/// # The problem
///
/// The EL saturator has **no symmetry and no inverse rule** — it reads the two
/// variants only to close its role hierarchy over signed roles (#180,
/// `RUSTDL_SAT_SIGNED_ROLE_SUPER`), which yields named inclusions but never the
/// backward edge. Admitting them to
/// a fragment gate unconditionally would therefore be a textbook D10 bug (gate
/// certifies the closure complete while the engine drops the axiom): with
/// `Symmetric(r)`, `A ⊑ ∃r.B` and `Range(r, E)` the backward edge `r(y, x)`
/// forces `A ⊑ E`, which the saturator never derives.
///
/// # What is admitted, and why it is sound-complete
///
/// A role id is **observable** when some axiom or concept can *read* its edge
/// set. The saturator's — and OWL's — only edge readers are: an occurrence in
/// any concept (`∃q.C`, `∀q.C`, `≥/≤n q.C`, `Self(q)`), `ObjectPropertyDomain`
/// / `ObjectPropertyRange`, being a *part* of a role chain,
/// `Functional` / `InverseFunctional` / `Reflexive` / `Irreflexive` /
/// `Asymmetric` / `DisjointObjectProperties`, an `ABox` (negative) property
/// assertion, or being **below** an observable role in the property hierarchy
/// (`q ⊑ s`, `s` observable ⟹ `q` observable, closed to a fixpoint; the
/// `EquivalentObjectProperties` members are mutually `⊑`-related).
///
/// `TransitiveRole(q)` is deliberately **not** a read: transitivity only
/// enlarges `q`'s own edge set, which is unobservable unless some genuine
/// reader above also mentions `q`. Neither are the symmetry / inverse
/// declarations under test, nor a role in the *super* position of a chain or of
/// `SubObjectPropertyOf` (that position only *receives* edges).
///
/// **Claim.** If `r` is non-observable, dropping `SymmetricRole(r)` changes no
/// class subsumption. *Proof.* Dropping an axiom only weakens the theory, so no
/// new entailment appears (FP-safe unconditionally). For completeness, take any
/// model `M` of the ontology minus the dropped declarations with `x ∈ C \ D`.
/// Non-observability is closed upward through `⊑` (contrapositive of the
/// hierarchy rule: every super-role of a non-observable role is itself
/// non-observable), so let `M'` extend `M` by closing the edge sets of the
/// non-observable roles under symmetry, under transitivity where declared, and
/// under the `⊑` edges among themselves — this only *adds* edges, and only to
/// non-observable roles. No concept mentions a non-observable role, so every
/// concept extension (hence `x ∈ C \ D`) is unchanged. No axiom is broken
/// either: the axiom shapes that adding `q`-edges could violate — `∀q.C`,
/// `≤n q`, `Functional`, domain/range, `Asymmetric`, `Irreflexive`, disjoint
/// properties, a negative assertion, a chain in which `q` is a part — all make
/// `q` observable by definition, and `SubObjectPropertyOf(t, q)` for an
/// observable `t` stays satisfied because `q` only grew. So `M' ⊨` the full
/// ontology *including* the symmetry declarations, and `C ⊑ D` is not entailed
/// there either. ∎ `InverseObjectProperties(p, q)` is the same argument with
/// `p^{M'}` and `q^{M'}` set to a common edge set and its converse; it requires
/// **both** roles to be non-observable.
///
/// The saturator's signed role closure (#180) does read admitted declarations,
/// and can derive a named `x ⊑ y` that crosses one. That cannot change an
/// answer on a gated ontology: the gates reject every other signed source, so
/// after the last crossing the path to `y` is told named `⊑` edges from a
/// non-observable role, which makes `y` non-observable too (the hierarchy rule
/// above). Nothing reads `y`, so the new inclusion has no consumer. Pinned by
/// `sat_signed_role_super.rs`'s gated-ontology test.
///
/// Polarity is ignored throughout (everything is keyed on `RoleId`): symmetry
/// of `r⁻` is symmetry of `r`, and treating `r⁻`'s occurrences as `r`'s can
/// only over-approximate observability, i.e. admit fewer declarations.
#[derive(Debug, Default)]
pub(crate) struct BareRoleDecls {
    /// `false` ⟹ every query answers "not inert", i.e. the exact pre-flag
    /// behaviour (the declarations keep kicking the ontology off the fast path).
    enabled: bool,
    /// Role ids whose edge set some axiom or concept CAN read.
    observable: HashSet<RoleId>,
}

impl BareRoleDecls {
    pub(crate) fn analyze(internal: &InternalOntology) -> Self {
        if !crate::fragment_bare_decl_enabled() {
            return Self::default();
        }
        let mut observable: HashSet<RoleId> = HashSet::new();
        // (1) Every role mentioned by ANY interned concept expression. Scanning
        // the whole pool (rather than only axiom-reachable concepts) is the
        // conservative direction: a stale interning can only mark MORE roles
        // observable, never fewer.
        for (_, expr) in internal.concepts.iter_with_ids() {
            match expr {
                ConceptExpr::Some(r, _)
                | ConceptExpr::All(r, _)
                | ConceptExpr::Min(_, r, _)
                | ConceptExpr::Max(_, r, _)
                | ConceptExpr::SelfRestriction(r) => {
                    observable.insert(r.role_id());
                }
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::Not(_)
                | ConceptExpr::And(_)
                | ConceptExpr::Or(_) => {}
            }
        }
        // (2) Axiom positions that READ a role's edges, plus the `sub ⊑ sup`
        // pairs the fixpoint in (3) propagates observability along.
        //
        // The match is deliberately EXHAUSTIVE (no `_` arm): a new `Axiom`
        // variant must be classified as reader / non-reader by hand rather than
        // silently defaulting to "harmless".
        let mut sub_sup: Vec<(RoleId, RoleId)> = Vec::new();
        for ax in &internal.axioms {
            match ax {
                Axiom::SubObjectPropertyOf { sub, sup } => match sub {
                    SubRolePath::Role(r) => sub_sup.push((r.role_id(), sup.role_id())),
                    SubRolePath::Chain(parts) => {
                        // A chain PART is matched against existing edges — a
                        // read. The chain's `sup` only receives edges.
                        for p in parts {
                            observable.insert(p.role_id());
                        }
                    }
                },
                Axiom::EquivalentObjectProperties(roles) => {
                    for a in roles {
                        for b in roles {
                            if a.role_id() != b.role_id() {
                                sub_sup.push((a.role_id(), b.role_id()));
                            }
                        }
                    }
                }
                Axiom::ObjectPropertyDomain { role, .. }
                | Axiom::ObjectPropertyRange { role, .. }
                | Axiom::FunctionalRole(role)
                | Axiom::InverseFunctionalRole(role)
                | Axiom::AsymmetricRole(role)
                | Axiom::ReflexiveRole(role)
                | Axiom::IrreflexiveRole(role)
                | Axiom::ObjectPropertyAssertion { role, .. }
                | Axiom::NegativeObjectPropertyAssertion { role, .. } => {
                    observable.insert(role.role_id());
                }
                Axiom::DisjointObjectProperties(roles) => {
                    for r in roles {
                        observable.insert(r.role_id());
                    }
                }
                // NOT readers. `TransitiveRole` only enlarges the role's own
                // edge set; the symmetry/inverse declarations are the axioms
                // under test; the class axioms carry roles only inside concepts,
                // already covered by the pool scan in (1).
                Axiom::TransitiveRole(_)
                | Axiom::SymmetricRole(_)
                | Axiom::InverseObjectProperties(_, _)
                | Axiom::SubClassOf { .. }
                | Axiom::EquivalentClasses(_)
                | Axiom::DisjointClasses(_)
                | Axiom::DisjointUnion { .. }
                | Axiom::ClassAssertion { .. }
                | Axiom::SameIndividual(_)
                | Axiom::DifferentIndividuals(_)
                | Axiom::DeclareClass(_)
                | Axiom::DeclareObjectProperty(_)
                | Axiom::DeclareNamedIndividual(_) => {}
            }
        }
        // (3) Downward closure: `sub ⊑ sup` with an observable `sup` makes
        // `sub` observable too (edges pushed up are then read above).
        loop {
            let mut grew = false;
            for (sub, sup) in &sub_sup {
                if observable.contains(sup) && observable.insert(*sub) {
                    grew = true;
                }
            }
            if !grew {
                break;
            }
        }
        Self {
            enabled: true,
            observable,
        }
    }

    /// True iff `role`'s edge set is provably unread, so a symmetry / inverse
    /// declaration over it is semantically inert for class subsumption.
    fn unread(&self, role: Role) -> bool {
        self.enabled && !self.observable.contains(&role.role_id())
    }
}

/// Shared `SymmetricRole` / `InverseObjectProperties` arm for both fragment
/// gates. See [`BareRoleDecls`] for the soundness argument. Returns `false`
/// (i.e. "kick the ontology off the fast path") whenever the flag is off,
/// preserving the pre-flag verdict exactly.
fn is_inert_bare_role_decl(ax: &Axiom, bare: &BareRoleDecls) -> bool {
    match ax {
        Axiom::SymmetricRole(r) => bare.unread(*r),
        Axiom::InverseObjectProperties(p, q) => bare.unread(*p) && bare.unread(*q),
        _ => false,
    }
}

/// True for the five `ABox` assertion axiom forms (individual-level). Used by
/// Lever 1 ([`tbox_only_saturator_eligible`]) to restrict the fragment gate to
/// the `TBox`. Kept in sync with [`has_abox_axioms`].
fn is_abox_axiom(ax: &Axiom) -> bool {
    matches!(
        ax,
        Axiom::ClassAssertion { .. }
            | Axiom::ObjectPropertyAssertion { .. }
            | Axiom::NegativeObjectPropertyAssertion { .. }
            | Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_)
    )
}

/// True if `c` is `Atomic` in the concept pool.
///
/// This is the predicate that matches what the engine's `disjoint_pairs`
/// collector keeps: members are filtered to `ConceptExpr::Atomic` only
/// (`collect_el_rules`, the `DisjointClasses` arm). Used by the `DisjointClasses`
/// gate arms so the fragment check never admits a member the engine will drop.
fn is_atomic_concept(c: ConceptId, pool: &ConceptPool) -> bool {
    matches!(pool.get(c), ConceptExpr::Atomic(_))
}

/// True if `c` is a filler this gate will certify for
/// `ObjectPropertyDomain` / `ObjectPropertyRange` positions:
/// - `Atomic` — stored in `role_domains` / `role_ranges` and propagated.
/// - `Bot`    — stored in `poisoned_roles`; any `∃r.*` class becomes unsat.
/// - `Top`    — dropped by the engine, but semantically trivial: `Domain(r, ⊤)`
///   adds no subsumptions, so dropping it is sound (no missed entailment).
///
/// **This predicate is now STRICTER than the engine.** It used to be exact —
/// gate-admitted ⟺ engine-handled-or-trivial. Since `ed2ab5f` and `ed94a81`
/// `collect_el_rules` calls `atomic_conjuncts`, so it also
/// - handles an `And` of atomics COMPLETELY (a logical identity), and
/// - handles a MIXED `And` PARTIALLY, contributing the atomic conjuncts only.
///
/// Refusing both is right for this gate's own job, which is to never certify
/// `pure-EL` over an axiom the saturator handles only in part — that is the D10
/// shape. **But do not read refusal as "the answer is still complete."** A
/// refused axiom routes to the hybrid path, whose tier walk only discovers a
/// non-closure pair `sub ⊑ sup` when `closure_count(sub) > closure_count(sup)`;
/// a dropped or partial filler is exactly when the EL closure fails to make
/// those counts monotone. `Domain(r, ∃s.Z)` with `∃s.Z ⊑ W` loses `X ⊑ W`, and
/// `Domain(r⁻, P)` loses its pair outright — both with `direct_subsumptions: []`
/// and `incomplete: false`, both confirmed by Konclude and `HermiT`, and both
/// recovered by `RUSTDL_CLASSIFY_SAME_TIER=1` but by no `trust_sat` /
/// hypertableau flag. Those are PRE-EXISTING misses, not consequences of the
/// decomposition work, and `Classification::completeness_guaranteed` still
/// admits their `Horn` verdict — so `disjoint --json` reports
/// `incomplete: false` on them too.
///
/// The fully decomposable case is therefore a MISSED FAST PATH rather than a
/// missed answer, and for a specific reason: on an otherwise-EL ontology the
/// saturator's closure is complete, so the tier walk reproduces it exactly.
/// `Domain(r, P ⊓ Q)` gets the same rows as the atomic spelling; it is only
/// banner-reported `Horn` instead of `pure-EL`.
///
/// Do NOT widen this by pattern-matching `And` here — that re-creates the drift
/// this comment exists to record. **And do not widen it by delegating to
/// `atomic_conjuncts` either: that function returns a PARTIAL subset by design,
/// so a `!atomic_conjuncts(c).is_empty()` gate would admit the MIXED filler and
/// manufacture the exact D10 regression described above.** Delegation needs the
/// engine to expose an ALL-atomic predicate (or this gate to compare
/// `atomic_conjuncts(c).len()` against the filler's own conjunct count). Gate
/// the flip on a two-arm ORE sweep: it moves ontologies onto the
/// saturation-only fast path. See `collect_el_rules`, the
/// `ObjectPropertyDomain` arm.
fn is_atomic_or_trivial_concept(c: ConceptId, pool: &ConceptPool) -> bool {
    matches!(
        pool.get(c),
        ConceptExpr::Atomic(_) | ConceptExpr::Bot | ConceptExpr::Top
    )
}

fn is_el_axiom(ax: &Axiom, pool: &ConceptPool, bare: &BareRoleDecls) -> bool {
    match ax {
        // Bare (semantically inert) symmetry / inverse declaration — see
        // `BareRoleDecls`. Gated by `RUSTDL_FRAGMENT_BARE_DECL` (default ON since 0.4.7);
        // flag-off `unread` is constant-`false`, so this arm falls through to
        // the pre-flag `_ => false`.
        Axiom::SymmetricRole(_) | Axiom::InverseObjectProperties(_, _)
            if is_inert_bare_role_decl(ax, bare) =>
        {
            true
        }
        Axiom::SubClassOf { sub, sup } => is_el_concept(*sub, pool) && is_el_concept(*sup, pool),
        Axiom::EquivalentClasses(members) => members.iter().all(|c| is_el_concept(*c, pool)),
        // D10 gate tightening (Bug A): `DisjointClasses` members are filtered to
        // `Atomic` by the engine's `disjoint_pairs` collector (see
        // `collect_el_rules`, lines that do `filter_map(|c| match … Atomic(id) =>
        // Some(*id), _ => None)`). A non-atomic member (e.g. `ObjectUnionOf`) is
        // silently dropped, so the engine sees a singleton or empty member list and
        // emits no pairs — a sound-completeness hole when the full disjoint
        // semantics would entail a real unsatisfiability. Require every member
        // to be `Atomic` so the gate matches exactly what the engine keeps.
        // `Bot` and `Top` members are also dropped by the engine; `Bot` is trivial
        // (A ⊓ ⊥ ⊑ ⊥ always); `Top` is non-trivial (`DisjointClasses(A, ⊤)` entails
        // `A ⊑ ⊥`) but the engine drops it too — reject both so the gate stays safe.
        Axiom::DisjointClasses(members) => members.iter().all(|c| is_atomic_concept(*c, pool)),
        Axiom::SubObjectPropertyOf { sub, sup } => {
            if sup.is_inverse() {
                return false;
            }
            match sub {
                SubRolePath::Role(r) => !r.is_inverse(),
                SubRolePath::Chain(parts) => {
                    parts.len() == 2 && parts.iter().all(|r| !r.is_inverse())
                }
            }
        }
        Axiom::EquivalentObjectProperties(roles) => roles.iter().all(|r| !r.is_inverse()),
        Axiom::TransitiveRole(role) => !role.is_inverse(),
        // D10 gate tightening (Bug B): `role_domains` / `role_ranges` in the engine
        // accept ONLY `Atomic` fillers (or `Bot` via `poisoned_roles`). A conjunctive
        // filler `And(:P :Q)` is silently dropped, so `X ⊑ ∃r.⊤` + `Domain(r)=P⊓Q`
        // misses `X ⊑ P` and `X ⊑ Q` while the gate claims "complete". Restrict to
        // `Atomic`, `Bot` (handled by `poisoned_roles`), and `Top` (trivially `⊤`
        // — `Domain(r, ⊤)` adds no subsumptions, so dropping it is sound).
        Axiom::ObjectPropertyDomain { role, domain } => {
            !role.is_inverse() && is_atomic_or_trivial_concept(*domain, pool)
        }
        Axiom::ObjectPropertyRange { role, range } => {
            !role.is_inverse() && is_atomic_or_trivial_concept(*range, pool)
        }
        Axiom::DeclareClass(_)
        | Axiom::DeclareObjectProperty(_)
        | Axiom::DeclareNamedIndividual(_) => true,
        // Everything else (ABox assertions, role characteristics that
        // expand to cardinality, disjoint object properties, ...) is
        // outside the saturation fragment.
        _ => false,
    }
}

fn is_el_concept(c: ConceptId, pool: &ConceptPool) -> bool {
    owl_dl_core::nesting::deep(|| {
        match pool.get(c) {
            // Bot (Lever 1b): `⊥` is EL — `X ⊑ ⊥` (unsatisfiability) and `A⊓B ⊑ ⊥`
            // (disjointness) are both reasoned over completely by the saturator's
            // Bot/disjointness machinery. Sound here because `is_pure_el` admits NO
            // functional role (is_el_axiom rejects FunctionalRole), so the
            // disjoint×functional-merge interaction excluded from
            // `saturator_complete_fragment` cannot arise on this arm.
            ConceptExpr::Top | ConceptExpr::Atomic(_) | ConceptExpr::Bot => true,
            ConceptExpr::And(ops) => ops.iter().all(|op| is_el_concept(*op, pool)),
            ConceptExpr::Some(role, body) => !role.is_inverse() && is_el_concept(*body, pool),
            _ => false,
        }
    })
}

/// The fragment on which the **EL saturator is COMPLETE** — the sound gate
/// for the Horn-shortcircuit (Phase D10, 2026-06-09). A *clausal*-Horn
/// ontology is NOT enough: the saturator is complete on EL plus the
/// extensions its rules actually run (role hierarchy, length-≤2 chains,
/// transitivity, functional / inverse-functional witness-merge, domain,
/// range), but it has **no ∀-rule and no qualified-cardinality / general
/// disjunction reasoning**. So `∀`, `≤n`, `⊔`, nominals, inverse-role *use*,
/// etc. can make it silently MISS entailments while the closure reports
/// "complete" — proven by `∃p.K3 ⊓ ∀p.K1020` + `K3 ⊓ K1020 ⊑ ⊥`, which is
/// clausal-Horn yet the saturator reports C satisfiable. (Earlier the
/// shortcircuit keyed on `analyze_fragment == Horn`, which is exactly this
/// unsound clausal test.)
///
/// This is a STRICT allowlist anchored to the constructs the saturator's
/// rules genuinely process (the D9 fragment map: COMPLETE = Atomic / ⊓ / ∃ /
/// the listed role axioms); anything outside ⟹ `false` ⟹ the caller falls
/// back to the sound+complete hybrid path. `DisjointClasses` (and the
/// lowered-`⊥` form `A ⊓ B ⊑ ⊥`) IS admitted when no functional or
/// inverse-functional role is present (`disjoint_ok = true`) — the
/// disjoint×functional-merge interaction is unproven, so when a cardinality
/// role exists both forms fall back to the hybrid path. `DisjointUnion`
/// remains deliberately EXCLUDED (its disjunctive covering `C ≡ ⊔Di` is
/// out-of-fragment). Pure-EL+disjoint takes the separate [`is_pure_el`] arm
/// regardless. GALEN/notgalen (functional, no disjoint, no ∀, no chains>2,
/// no inverse) stay on the fast path — verified by
/// `galen_notgalen_in_saturator_fragment` + the corpus FP/MISSED gate.
/// The gate both `classify` dispatch sites use for the saturation fast path: an input it
/// admits is classified by the EL saturator alone and reported complete. Shared with
/// [`crate::certified_unlowered`], so layer 2 of the pure-EL guard checks exactly this.
pub(crate) fn saturation_fast_path_admits(internal: &InternalOntology) -> bool {
    is_pure_el(internal)
        || (crate::horn_shortcircuit_enabled() && saturator_complete_fragment(internal))
        || (crate::classify_tbox_fragment_enabled() && tbox_only_saturator_eligible(internal))
}

/// Whether the EL saturation finds each empty class and each subsumption of this ontology *if it is
/// consistent*. Narrower than the gate above: pure EL
/// without the assertions, so neither functional roles, for which the guarantee does not hold
/// either (#124), nor nominals, nor data values that need reasoning by cases.
///
/// Without nominals the assertions only matter for consistency: put a model of the class and
/// property axioms beside one of the whole ontology, and no axiom can tell.
pub(crate) fn saturation_decides_classes(internal: &InternalOntology) -> bool {
    is_pure_el_impl(internal, true)
        && !crate::ontology_uses_nominals(internal)
        && !owl_dl_core::convert::data_case_split_risk(internal)
}

/// An axiom the fast-path gates admit although the EL lowering deliberately makes no
/// rule of it, so an `unlowered` record on it is no certification gap:
/// - the conversion-derived `∃R.⊤ ⊑ ≤1 R` (functional) and its inverse-functional twin,
///   which `is_saturator_axiom` recognises and the saturator's functional bitset
///   enforces instead;
/// - an `ABox` axiom, which `tbox_only_saturator_eligible` skips (a nominal-free `ABox`
///   is irrelevant to class subsumption).
pub(crate) fn admitted_without_lowering(ax: &Axiom, internal: &InternalOntology) -> bool {
    if is_abox_axiom(ax) {
        return true;
    }
    let Axiom::SubClassOf { sub, sup } = ax else {
        return false;
    };
    let pool = &internal.concepts;
    let roles = |pick: fn(&Axiom) -> Option<Role>| -> HashSet<Role> {
        internal.axioms.iter().filter_map(pick).collect()
    };
    let functional = roles(|a| match a {
        Axiom::FunctionalRole(r) => Some(*r),
        _ => None,
    });
    let inverse_functional = roles(|a| match a {
        Axiom::InverseFunctionalRole(r) => Some(*r),
        _ => None,
    });
    let top_exists_over = |accept: &dyn Fn(&Role) -> bool| {
        matches!(
            pool.get(*sub),
            ConceptExpr::Some(role, filler)
                if matches!(pool.get(*filler), ConceptExpr::Top) && accept(role)
        )
    };
    (is_derived_functional_max(*sup, pool, &functional)
        && top_exists_over(&|r| functional.contains(r)))
        || (owl_dl_core::convert::inverse_functional_max_enabled()
            && is_derived_inverse_functional_max(*sup, pool, &inverse_functional)
            && top_exists_over(&|r| inverse_functional.contains(&r.flip())))
}

pub(crate) fn saturator_complete_fragment(internal: &InternalOntology) -> bool {
    saturator_complete_fragment_impl(internal, false)
}

/// Backing check for [`saturator_complete_fragment`]. `skip_abox` ⟹ evaluate the
/// fragment allowlist over the `TBox` only (Lever 1). The functional-role /
/// disjoint-gating prelude is computed over ALL axioms (harmless — `ABox`
/// assertions declare no role characteristics), so only the final per-axiom
/// allowlist walk is `TBox`-restricted.
fn saturator_complete_fragment_impl(internal: &InternalOntology, skip_abox: bool) -> bool {
    // The same set-level rejections as `is_pure_el_impl`.
    if fragment_rejects_set_level(internal) {
        return false;
    }
    // The set of roles for which conversion emitted a derived `∃R.⊤ ⊑ ≤1 R`
    // GCI: `FunctionalRole(r) → r` (FORWARD only — `derive_functional_max_
    // cardinality` does not emit for inverse-functional).
    //
    // WHY THIS IS SOUND-COMPLETE on the fast path: the saturator is complete on
    // EL+functional via its FunctionalRole BITSET (the D10 allowlist + the
    // role-axiom arm below) — functionality is enforced by the bitset, NOT by
    // this derived GCI, so the GCI is REDUNDANT on the fast path. Recognizing
    // the EXACT derived shape (only when backed by a matching `FunctionalRole`
    // axiom) keeps the fragment verdict identical to the pre-derivation
    // ontology; without it, the `Max` would spuriously kick EL+functional
    // ontologies (GALEN/notgalen) off the fast path. Empirically confirmed:
    // GALEN classifies on the fast path with the GCI present (closure 27997 =
    // Konclude, FP=0/MISSED=0, ~0.5 s) — see the corpus closure-diff gate.
    //
    // FP-CRITICAL: a user-written `≤1 R` with NO functional declaration is NOT
    // in this set ⇒ still rejected (no bitset enforces it; accepting it would
    // be a silently-dropped real `≤1` = unsound completeness, the D10 bug
    // class). Pinned by `saturator_fragment_rejects_user_unqualified_max_
    // without_functional`.
    let functional_roles: HashSet<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(r) => Some(*r),
            _ => None,
        })
        .collect();
    // Collected as a SET (not just a presence check) because
    // `is_derived_inverse_functional_max` needs to ask whether a specific role is
    // inverse-functional, to recognise the `RUSTDL_INVERSE_FUNC_MAX` derived GCI.
    let inverse_functional_roles: HashSet<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::InverseFunctionalRole(r) => Some(*r),
            _ => None,
        })
        .collect();
    // Disjointness is admitted only when there is no functional / inverse-
    // functional role: the disjoint×functional-merge interaction is unproven
    // (a later increment), so disjoint+functional falls to the hybrid path.
    let has_cardinality_role = functional_roles.iter().next().is_some()
        || inverse_functional_roles.iter().next().is_some();
    let disjoint_ok = !has_cardinality_role;
    let bare = BareRoleDecls::analyze(internal);
    internal
        .axioms
        .iter()
        .filter(|ax| !(skip_abox && is_abox_axiom(ax)))
        .all(|ax| {
            is_saturator_axiom(
                ax,
                &internal.concepts,
                &functional_roles,
                &inverse_functional_roles,
                disjoint_ok,
                &bare,
            )
        })
}

/// Classes mentioned by at least one axiom OUTSIDE the saturator's complete
/// fragment ("tainted"), as a `num_classes`-length bitvector.
///
/// Diagnostic support for the per-class certification question
/// (`docs/2026-08-16-label-cache-reproduces-the-closure.md`). The shipped gate
/// [`saturator_complete_fragment`] is per-ONTOLOGY: one out-of-fragment axiom
/// anywhere rejects the whole file, so `ore_ont_11311` pays a per-class wedge
/// search for all 8,022 classes even though every one of them turns out to
/// agree with the closure exactly. The obvious refinement is per-CLASS, and its
/// crudest form is "certify `C` when nothing in `closure(C)` is tainted".
///
/// This function exists to SCORE that candidate offline before anything is
/// built on it; it is called only from the `RUSTDL_DUMP_LABELS` path and gates
/// nothing. The prelude (functional roles, `disjoint_ok`, bare declarations) is
/// copied from [`saturator_complete_fragment_impl`] deliberately so the taint
/// and the real gate cannot disagree about what "out of fragment" means.
fn tainted_classes(internal: &InternalOntology, num_class_ids: usize) -> Vec<bool> {
    let functional_roles: HashSet<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::FunctionalRole(r) => Some(*r),
            _ => None,
        })
        .collect();
    let inverse_functional_roles: HashSet<Role> = internal
        .axioms
        .iter()
        .filter_map(|ax| match ax {
            Axiom::InverseFunctionalRole(r) => Some(*r),
            _ => None,
        })
        .collect();
    let has_cardinality_role = functional_roles.iter().next().is_some()
        || inverse_functional_roles.iter().next().is_some();
    let disjoint_ok = !has_cardinality_role;
    let bare = BareRoleDecls::analyze(internal);
    let mut tainted = vec![false; num_class_ids];
    let mut buf: Vec<owl_dl_core::ClassId> = Vec::new();
    for ax in &internal.axioms {
        if is_saturator_axiom(
            ax,
            &internal.concepts,
            &functional_roles,
            &inverse_functional_roles,
            disjoint_ok,
            &bare,
        ) {
            continue;
        }
        buf.clear();
        owl_dl_core::locality::collect_classes_in_axiom(ax, &internal.concepts, &mut buf);
        // ─── BEGIN report-position ↔ ClassId conversion boundary ─────────
        // Pure id space on both sides: `collect_classes_in_axiom` yields
        // `ClassId`s and `tainted` is sized by the CLASS-ID space (the caller
        // passes `ReportedClasses::num_class_ids`, not the report count — it
        // used to pass the report count `n`, which silently dropped every id
        // above it and marked the wrong slot for any `DKey`).
        for c in &buf {
            if let Some(slot) = tainted.get_mut(c.index() as usize) {
                *slot = true;
            }
        }
        // ─── END report-position ↔ ClassId conversion boundary ───────────
    }
    tainted
}

/// Lever 1 eligibility: the ontology has an `ABox`, uses NO nominals, and its
/// `TBox` (all non-`ABox` axioms) lies in the saturator's complete fragment
/// (pure-EL, or the EL+functional/hierarchy/chains fragment). When true, the
/// nominal-free `ABox` is provably irrelevant to class subsumption, so the
/// ontology can take the saturation-only fast path instead of the O(n²)
/// per-pair hybrid loop. **Sound by construction** — see
/// [`crate::classify_tbox_fragment_enabled`]. Env gating is the caller's job
/// (mirrors [`saturator_complete_fragment`], a pure predicate).
pub(crate) fn tbox_only_saturator_eligible(internal: &InternalOntology) -> bool {
    has_abox_axioms(internal)
        && !crate::ontology_uses_nominals(internal)
        && (is_pure_el_impl(internal, true)
            || (crate::horn_shortcircuit_enabled()
                && saturator_complete_fragment_impl(internal, true)))
}

/// True iff `c` is exactly the derived functional-enforcement consequent
/// `≤1 role.⊤` (`Max(1, role, Top)` unqualified) AND `role` carries a matching
/// functional axiom (so the saturator's bitset enforces it). Used to accept
/// the `SubClassOf{∃role.⊤, ≤1 role}` GCI emitted by
/// `derive_functional_max_cardinality` without losing the EL fast path.
fn is_derived_functional_max(
    c: ConceptId,
    pool: &ConceptPool,
    functional_roles: &HashSet<Role>,
) -> bool {
    matches!(
        pool.get(c),
        ConceptExpr::Max(1, role, filler)
            if matches!(pool.get(*filler), ConceptExpr::Top)
                && functional_roles.contains(role)
    )
}

/// As [`is_derived_functional_max`] but for the INVERSE-functional derivation
/// (`RUSTDL_INVERSE_FUNC_MAX`): `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤` emitted from
/// `InverseFunctionalRole(r)`, so the `Max`'s role is the INVERSE of a declared
/// inverse-functional role.
///
/// Recognising it keeps ontologies carrying an inverse-functional role on the
/// saturation fast path. **Sound for the same reason the bare
/// `InverseFunctionalRole` admission is** (see the long note on that arm): in this
/// fragment there are no nominals, no `ABox` and no inverse role *use*, so the
/// canonical model is a tree, every witness has exactly one predecessor, and an
/// at-most-one bound on `r⁻` is satisfied by construction. The saturator dropping it
/// costs nothing *there*; the derived GCI exists for the WEDGE, which does enforce it
/// and needs it to trigger the predecessor-walking merge.
fn is_derived_inverse_functional_max(
    c: ConceptId,
    pool: &ConceptPool,
    inverse_functional_roles: &HashSet<Role>,
) -> bool {
    matches!(
        pool.get(c),
        ConceptExpr::Max(1, role, filler)
            if matches!(pool.get(*filler), ConceptExpr::Top)
                && inverse_functional_roles.contains(&role.flip())
    )
}

pub(crate) fn is_saturator_axiom(
    ax: &Axiom,
    pool: &ConceptPool,
    functional_roles: &HashSet<Role>,
    inverse_functional_roles: &HashSet<Role>,
    disjoint_ok: bool,
    bare: &BareRoleDecls,
) -> bool {
    match ax {
        // Bare (semantically inert) symmetry / inverse declaration — see
        // `BareRoleDecls`. Gated by `RUSTDL_FRAGMENT_BARE_DECL` (default ON since 0.4.7);
        // flag-off `unread` is constant-`false`, so this arm falls through to
        // the pre-flag `_ => false`.
        Axiom::SymmetricRole(_) | Axiom::InverseObjectProperties(_, _)
            if is_inert_bare_role_decl(ax, bare) =>
        {
            true
        }
        // Recognize the derived functional-enforcement GCI
        // `∃role.⊤ ⊑ ≤1 role` (role backed by a matching functional axiom) so
        // it does NOT kick the ontology off the fast path. Exact shape only.
        // NOTE: the sub-role and sup-role are not required to be the SAME role
        // — a hypothetical `∃R.⊤ ⊑ ≤1 S` with both R,S functional is still
        // accepted. That is sound: S functional ⇒ the bitset already enforces
        // global `≤1 S` (strictly stronger than the gated form), so the
        // saturator loses nothing. `derive_functional_max_cardinality` only
        // ever emits the same-role shape, so this is a theoretical case.
        Axiom::SubClassOf { sub, sup }
            if is_derived_functional_max(*sup, pool, functional_roles)
                && matches!(
                    pool.get(*sub),
                    ConceptExpr::Some(role, filler)
                        if matches!(pool.get(*filler), ConceptExpr::Top)
                            && functional_roles.contains(role)
                ) =>
        {
            true
        }
        // Same, for the INVERSE-functional derivation `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤`
        // (`RUSTDL_INVERSE_FUNC_MAX`, default ON since 2026-08-22). Without this arm, that
        // flag would push every inverse-functional-bearing ontology off the fast
        // path — a large silent perf regression for a flag whose purpose is a
        // narrow realize fix. Sound for the reason given on
        // `is_derived_inverse_functional_max`.
        //
        // GATED ON THE FLAG, and the gating is not redundant. With the flag off no
        // DERIVED `≤1 r⁻` exists, but a HAND-WRITTEN one does not care about the flag —
        // so an ungated arm would newly admit `InverseFunctionalRole(r)` +
        // user-written `∃r⁻.⊤ ⊑ ≤1 r⁻.⊤` to the fast path at the DEFAULT, a
        // behaviour change on a path this flag is supposed to leave untouched. The
        // guard makes flag-off byte-identical to pre-change by construction rather
        // than by corpus spot-check — the spot-check (pizza/ro/sio) is INERT here,
        // none of them has that shape. Pinned by
        // `handwritten_inverse_max_is_admitted_only_under_the_flag`.
        Axiom::SubClassOf { sub, sup }
            if owl_dl_core::convert::inverse_functional_max_enabled()
                && is_derived_inverse_functional_max(*sup, pool, inverse_functional_roles)
                && matches!(
                    pool.get(*sub),
                    ConceptExpr::Some(role, filler)
                        if matches!(pool.get(*filler), ConceptExpr::Top)
                            && inverse_functional_roles.contains(&role.flip())
                ) =>
        {
            true
        }
        // Lower-`⊥` GCI (Lever 1b): `X ⊑ ⊥`. A CONJUNCTIVE LHS (`A⊓B ⊑ ⊥`) is a
        // disjointness assertion — gate on `disjoint_ok` exactly like a native
        // `DisjointClasses` (the disjoint×functional-merge interaction is
        // unproven, so it must fall back when a functional role is present). A
        // non-conjunctive `A ⊑ ⊥` is a plain single-class unsatisfiability with
        // no such interaction ⇒ always in-fragment. The LHS below `⊥` must still
        // be a saturator concept.
        Axiom::SubClassOf { sub, sup } if matches!(pool.get(*sup), ConceptExpr::Bot) => {
            is_saturator_concept(*sub, pool)
                && (disjoint_ok || !matches!(pool.get(*sub), ConceptExpr::And(_)))
        }
        Axiom::SubClassOf { sub, sup } => {
            is_saturator_concept(*sub, pool) && is_saturator_concept(*sup, pool)
        }
        Axiom::EquivalentClasses(members) => members.iter().all(|c| is_saturator_concept(*c, pool)),
        Axiom::SubObjectPropertyOf { sub, sup } => {
            !sup.is_inverse()
                && match sub {
                    SubRolePath::Role(r) => !r.is_inverse(),
                    SubRolePath::Chain(parts) => {
                        parts.len() == 2 && parts.iter().all(|r| !r.is_inverse())
                    }
                }
        }
        Axiom::EquivalentObjectProperties(roles) => roles.iter().all(|r| !r.is_inverse()),
        // `TransitiveRole` and `FunctionalRole` ARE processed by the saturator
        // (transitivity + length-2 chains / CR-chain, CR9 hierarchy, and the
        // Phase-2 functional witness-merge).
        //
        // `InverseFunctionalRole` is DIFFERENT and the distinction matters: the
        // saturator NEVER READS IT — `grep Axiom::InverseFunctionalRole
        // crates/owl-dl-saturation` finds nothing. Admitting it anyway is sound AND
        // complete, but for a structural reason rather than because a rule consumes
        // it, and the previous version of this comment claimed the latter ("the
        // Phase-2 functional / inverse-functional witness-merge"), which reads as a
        // textbook D10 defect (gate certifies COMPLETE while the engine drops the
        // axiom) and cost an investigation on 2026-08-18 to clear.
        //
        // WHY DROPPING IT IS COMPLETE HERE. Inverse-functionality constrains
        // PREDECESSORS: at most one `r`-predecessor per node. This fragment admits
        // no nominals, no `ABox` assertions (`ClassAssertion` /
        // `ObjectPropertyAssertion` are absent from this match) and no inverse role
        // USE, so the canonical model is a TREE — every `∃`-witness is created by
        // exactly one parent and therefore has exactly one predecessor. The
        // constraint is satisfied by construction and entails nothing extra.
        //
        // THE CONDITION IS LOAD-BEARING, NOT DECORATIVE. Two `r`-edges into one node
        // require identity forcing, which needs nominals or an `ABox` — both
        // excluded. **If this fragment is ever widened to nominals or `ABox`
        // assertions, this arm becomes a real D10 defect** and either the saturator
        // must consume inverse-functionality or this arm must be removed.
        //
        // Adjudicated empirically, not just argued: three probes in the fragment
        // where inverse-functionality could plausibly bite (shared filler; two
        // sub-roles of one inverse-functional role into one filler; inverse-functional
        // + functional + transitive on a chain) give closures IDENTICAL to Konclude.
        // Pinned by `inverse_functional_inert.rs`.
        Axiom::TransitiveRole(role) | Axiom::FunctionalRole(role) => !role.is_inverse(),
        // Deliberately a SEPARATE arm with an identical body, not merged into the one
        // above: the two are admitted for different reasons (that one because the
        // saturator implements the rule, this one because the rule is vacuous in a
        // tree model) and merging them is what let the misleading comment above
        // survive. `match_same_arms` is allowed here for that reason.
        #[allow(clippy::match_same_arms)]
        Axiom::InverseFunctionalRole(role) => !role.is_inverse(),
        // D10 gate tightening (Bug B): same restriction as `is_el_axiom` — only
        // `Atomic`, `Bot`, and `Top` fillers are handled by the engine; see the
        // comment on `is_el_axiom`'s Domain/Range arms above.
        Axiom::ObjectPropertyDomain { role, domain } => {
            !role.is_inverse() && is_atomic_or_trivial_concept(*domain, pool)
        }
        Axiom::ObjectPropertyRange { role, range } => {
            !role.is_inverse() && is_atomic_or_trivial_concept(*range, pool)
        }
        Axiom::DeclareClass(_)
        | Axiom::DeclareObjectProperty(_)
        | Axiom::DeclareNamedIndividual(_) => true,
        // DisjointClasses is complete in the saturator (DisjointnessClash +
        // process_unsat back-prop) on the EL+disjoint-no-functional Horn
        // fragment by construction. Admitted only when no functional /
        // inverse-functional role is present (see saturator_complete_fragment).
        //
        // D10 gate tightening (Bug A): the engine's `disjoint_pairs` collector
        // filters members to `Atomic` only; a non-atomic member is silently dropped,
        // causing missed entailments under the "complete" banner. Require every
        // member to be `Atomic` so the gate matches what the engine actually keeps.
        //
        // DisjointUnion is deliberately EXCLUDED (stays on the hybrid path):
        // (1) DisjointUnion{class, members} entails a disjunctive covering
        //     `class ≡ (member1 ⊔ … ⊔ memberN)` — an Or, which is
        //     out-of-fragment and `is_saturator_concept` rejects.
        // (2) The saturator reads it only in part: the disjointness and `member ⊑ class` of
        //     the atomic members, and the covering if all are atomic. Its union rules force
        //     the one member that is left, they do not reason by cases (`A ⊑ B ⊔ C`,
        //     `B ⊑ D`, `C ⊑ D` does not give `A ⊑ D`), so admitting DisjointUnion would
        //     report missed entailments as complete (the D10 unsound-completeness bug class).
        Axiom::DisjointClasses(members) => {
            disjoint_ok && members.iter().all(|c| is_atomic_concept(*c, pool))
        }
        // EXCLUDED ⟹ fall back to the hybrid path. All ABox assertions;
        // InverseObjectProperties decls; Symmetric / Asymmetric / Reflexive /
        // Irreflexive; DisjointObjectProperties; SameIndividual /
        // DifferentIndividuals — none fully reasoned over by the saturator.
        _ => false,
    }
}

/// Concept fragment the saturator reasons over completely: EL
/// (`Top` / `Atomic` / `⊓` / `∃` over forward roles). `Min(n≥1)` is a sound
/// existential under-approximation for subsumption but is EXCLUDED here
/// (conservative — `Min(≥2)` + functional is a cardinality interaction); and
/// `All` / `Max` / `Or` / `Not` / `Nominal` / `Bot`-filler all ⟹ `false`.
fn is_saturator_concept(c: ConceptId, pool: &ConceptPool) -> bool {
    owl_dl_core::nesting::deep(|| match pool.get(c) {
        ConceptExpr::Top | ConceptExpr::Atomic(_) => true,
        ConceptExpr::And(ops) => ops.iter().all(|op| is_saturator_concept(*op, pool)),
        ConceptExpr::Some(role, body) => !role.is_inverse() && is_saturator_concept(*body, pool),
        _ => false,
    })
}

// ─── CB Horn-ELHI eligibility gate (milestone 1 of the 2026-08-16
//     cb-horn-eli spec; docs/superpowers/specs/2026-08-16-cb-horn-eli-design.md) ───

/// True iff every axiom of `internal` lies in **Horn-ELHI** — the fragment the
/// planned consequence-based ELI engine (Kazakov, "Consequence-Driven
/// Reasoning for Horn SHIQ Ontologies", IJCAI 2009, restricted to ELHI + ⊥)
/// will be complete for:
///
/// - concepts: `⊤` / atomic / `⊓` / `∃r.C` (with `r` possibly an
///   `ObjectInverseOf` — inverse roles are the entire point of ELHI) / `⊥`;
/// - axioms: `SubClassOf` / `EquivalentClasses` / `DisjointClasses` over those,
///   `SubObjectPropertyOf` (incl. 2-step chains), `InverseObjectProperties`,
///   `TransitiveObjectProperty`, `ObjectPropertyDomain` / `Range` (expressible
///   in ELHI as `∃r.⊤ ⊑ C` / `∃r⁻.⊤ ⊑ C`, so complex fillers are admitted),
///   class / object-property declarations.
///
/// Everything else — `∀`, `⊔`, `¬`, all cardinality forms (incl.
/// `Functional` / `InverseFunctional`, which expand to `≤1`), nominals,
/// `Self`, ALL `ABox` axioms, `SymmetricRole` / `EquivalentObjectProperties`
/// (semantically in ELHI but not in the milestone-1 allowlist),
/// `DisjointUnion`, `DisjointObjectProperties`, reflexivity characteristics —
/// rejects via the explicit `_ => false` arm. STRICT ALLOWLIST, never a
/// denylist: a new `Axiom` / `ConceptExpr` variant is out-of-fragment until
/// someone proves the engine consumes it (the D10 lesson,
/// `memory/d10-bug-class-recipe.md`).
///
/// Data properties are lowered to object roles with synthetic `DKey` atomic
/// fillers at conversion, so "reject all datatype axioms" is enforced by
/// rejecting any atomic in the reserved [`owl_dl_core::DKEY_IRI_PREFIX`]
/// namespace (see [`is_cb_eli_concept`]). Known residual: a value-free
/// data-property axiom (`SubDataPropertyOf`, `DataPropertyDomain` over an
/// atomic) lowers to a plain role axiom indistinguishable from an object one —
/// admitted; semantically faithful under the dp-as-role lowering and inert for
/// class subsumption without a `DKey` consumer (which would reject).
///
/// **DEAD CODE by design for milestone 1**: nothing dispatches on this yet.
/// The only caller is the opt-in `RUSTDL_CB_ELI_PROBE` census diagnostic in
/// [`classify_top_down_internal`].
#[must_use]
pub fn cb_eli_eligible(internal: &InternalOntology) -> bool {
    cb_eli_eligible_impl(internal, false)
}

/// `TBox`-only variant of [`cb_eli_eligible`]: evaluate the allowlist over the
/// non-`ABox` axioms. **This is the variant a dispatcher should use**, and it is
/// the one the market was sized on.
///
/// **Why it exists.** `ore_ont_11311` — one of the two ontologies that motivated
/// the Horn-ELHI arc — is rejected by the strict gate with
/// `blocker=ClassAssertion`, because it carries 45,179 `oboInOwl#Subset`
/// assertions. Its `TBox` is textbook ELHI and class classification does not need
/// the `ABox` at all. That is the same trap Lever 1 hit: EL-`TBox`-plus-big-`ABox`
/// ontologies DNF'd because the Horn-shortcircuit gate counted `ABox` axioms, and
/// the shipped answer is `saturator_complete_fragment_impl(internal, skip_abox)`
/// plus `RUSTDL_CLASSIFY_TBOX_ONLY` (default ON since v0.3.25), verdict-safe for
/// class classification by monotonicity.
///
/// It moved the go/no-go: over the 141-ontology DNF tail the strict gate accepts
/// **5** and this one accepts **18**
/// (`docs/superpowers/specs/2026-08-16-cb-horn-eli-design.md` § OUTCOME).
///
/// **Soundness condition, not optional.** Dropping the `ABox` is safe for CLASS
/// classification only when the ontology is NOMINAL-FREE — a nominal ties a class
/// to an individual, so an assertion can force a subsumption. The ELHI allowlist
/// rejects `ObjectOneOf` everywhere, so anything reaching this predicate is
/// nominal-free by construction; **widening the fragment to nominals invalidates
/// this and must revisit it.** Pinned by
/// `tbox_only_still_rejects_out_of_fragment_tbox` and
/// `tbox_only_accepts_abox_over_elhi_tbox`.
#[must_use]
pub fn cb_eli_eligible_tbox_only(internal: &InternalOntology) -> bool {
    cb_eli_eligible_impl(internal, true)
}

fn cb_eli_eligible_impl(internal: &InternalOntology, skip_abox: bool) -> bool {
    internal
        .axioms
        .iter()
        .filter(|ax| !(skip_abox && is_abox_axiom(ax)))
        .all(|ax| is_cb_eli_axiom(ax, internal))
}

/// Axiom-level allowlist backing [`cb_eli_eligible`]. Modelled on
/// [`is_saturator_axiom`] / [`is_el_axiom`]; differences are exactly the ELHI
/// deltas: inverse roles allowed everywhere a role appears, `⊥` allowed as a
/// concept, complex `Domain` / `Range` fillers and `DisjointClasses` members
/// allowed (both reduce to in-fragment GCIs), and NO functional / bare-decl /
/// derived-`≤1` special cases (all cardinality is out).
fn is_cb_eli_axiom(ax: &Axiom, internal: &InternalOntology) -> bool {
    match ax {
        Axiom::SubClassOf { sub, sup } => {
            is_cb_eli_concept(*sub, internal) && is_cb_eli_concept(*sup, internal)
        }
        // `EquivalentClasses` = mutual SubClassOf; `DisjointClasses` = pairwise
        // `Ci ⊓ Cj ⊑ ⊥` — both in-fragment over ELHI concepts (⊥ is native to
        // the Kazakov calculus), so members need not be atomic here, unlike the
        // EL-saturator gates (whose engine's `disjoint_pairs` collector keeps
        // atomics only). Milestone 2+ MUST canary that the CB engine genuinely
        // consumes complex members (G5), or tighten this to atomic.
        Axiom::EquivalentClasses(members) | Axiom::DisjointClasses(members) => {
            members.iter().all(|c| is_cb_eli_concept(*c, internal))
        }
        // Role hierarchy incl. 2-step chains; sub, sup, and chain parts may all
        // be inverse (ELHI).
        Axiom::SubObjectPropertyOf { sub, sup: _ } => match sub {
            SubRolePath::Role(_) => true,
            SubRolePath::Chain(parts) => parts.len() == 2,
        },
        // Unconditionally in-fragment: declared inverses + transitivity
        // (Trans(r⁻) ≡ Trans(r), so inverse roles are fine on both), plus
        // class / object-property declarations (semantically inert).
        Axiom::InverseObjectProperties(_, _)
        | Axiom::TransitiveRole(_)
        | Axiom::DeclareClass(_)
        | Axiom::DeclareObjectProperty(_) => true,
        // Domain(r, C) ≡ ∃r.⊤ ⊑ C and Range(r, C) ≡ ∃r⁻.⊤ ⊑ C — with inverses
        // in-fragment, a complex (ELHI) filler is fine, unlike the EL gates'
        // atomic-or-trivial restriction.
        Axiom::ObjectPropertyDomain { role: _, domain } => is_cb_eli_concept(*domain, internal),
        Axiom::ObjectPropertyRange { role: _, range } => is_cb_eli_concept(*range, internal),
        // Everything else is out-of-fragment: all ABox assertion axioms AND
        // `DeclareNamedIndividual` (the milestone-1 allowlist admits class /
        // role declarations only), `SymmetricRole` / `EquivalentObjectProperties`
        // (ELHI-expressible but not allowlisted — revisit with census evidence),
        // Functional / InverseFunctional (≤1), Asymmetric / (Ir)Reflexive,
        // DisjointObjectProperties, DisjointUnion (disjunctive covering).
        _ => false,
    }
}

/// Concept-level allowlist backing [`cb_eli_eligible`]: `⊤` / atomic / `⊓` /
/// `∃r.C` (any role polarity) / `⊥`.
///
/// TOTAL and RECURSIVE — `∃r.∃s.⊥` must be accepted and `∃r.(A ⊔ B)` rejected
/// by recursion into the filler; a top-level match arm alone handles neither
/// (the `RUSTDL_EL_BOT_FILLER` lesson).
///
/// `Bot` arm: this deliberately follows [`is_el_concept`] (which HAS a `Bot`
/// arm), not [`is_saturator_concept`] (which does not). The saturator gate
/// omits `⊥` because the EL engine's completeness for it was unproven at the
/// time (the disjoint×functional-merge interaction); the CB engine is being
/// built to a published calculus in which `⊥` is native, the spec (§4) names
/// `⊥` and `DisjointClasses` as in-scope, and no functional role is admitted
/// here at all, so the interaction that scared the saturator gate cannot
/// arise. Milestone 2+ owes a canary that the engine consumes `⊥` (G5).
fn is_cb_eli_concept(c: ConceptId, internal: &InternalOntology) -> bool {
    owl_dl_core::nesting::deep(|| {
        match internal.concepts.get(c) {
            ConceptExpr::Top | ConceptExpr::Bot => true,
            // Reject synthetic DKey atomics: they are the lowered form of datatype
            // value/range constructs (`DataHasValue` / `DataSomeValuesFrom` / …),
            // and their semantics live in told-subsumption seeding + the
            // concrete-domain solver, which the CB engine will not run. Admitting
            // them would be a D10 bug (gate certifies complete, engine drops the
            // datatype containment).
            ConceptExpr::Atomic(cid) => {
                !owl_dl_core::is_dkey_iri(internal.vocabulary.class_iri(*cid))
            }
            ConceptExpr::And(ops) => ops.iter().all(|op| is_cb_eli_concept(*op, internal)),
            // Inverse role allowed — ObjectInverseOf in role position is exactly
            // what ELHI adds over ELH.
            ConceptExpr::Some(_role, body) => is_cb_eli_concept(*body, internal),
            // Nominal / Self / Not / Or / All / Min / Max: out.
            _ => false,
        }
    })
}

/// Census diagnostic for [`cb_eli_eligible`]: a short label naming the FIRST
/// out-of-fragment construct, or `None` iff eligible. Used by the
/// `RUSTDL_CB_ELI_PROBE` line so a corpus census can tally blockers.
/// Consistency with the gate is pinned by test
/// (`blocker_agrees_with_gate` in `tests/cb_eli_eligible.rs`).
#[must_use]
pub fn cb_eli_blocker(internal: &InternalOntology) -> Option<String> {
    for ax in &internal.axioms {
        if is_cb_eli_axiom(ax, internal) {
            continue;
        }
        // Name the axiom variant; for class axioms additionally name the
        // offending concept constructor when there is one.
        let (kind, concepts): (&str, Vec<ConceptId>) = match ax {
            Axiom::SubClassOf { sub, sup } => ("SubClassOf", vec![*sub, *sup]),
            Axiom::EquivalentClasses(m) => ("EquivalentClasses", m.clone()),
            Axiom::DisjointClasses(m) => ("DisjointClasses", m.clone()),
            Axiom::DisjointUnion { .. } => ("DisjointUnion", vec![]),
            Axiom::SubObjectPropertyOf { .. } => ("SubObjectPropertyOf", vec![]),
            Axiom::EquivalentObjectProperties(_) => ("EquivalentObjectProperties", vec![]),
            Axiom::DisjointObjectProperties(_) => ("DisjointObjectProperties", vec![]),
            Axiom::InverseObjectProperties(_, _) => ("InverseObjectProperties", vec![]),
            Axiom::ObjectPropertyDomain { domain, .. } => ("ObjectPropertyDomain", vec![*domain]),
            Axiom::ObjectPropertyRange { range, .. } => ("ObjectPropertyRange", vec![*range]),
            Axiom::TransitiveRole(_) => ("TransitiveRole", vec![]),
            Axiom::SymmetricRole(_) => ("SymmetricRole", vec![]),
            Axiom::AsymmetricRole(_) => ("AsymmetricRole", vec![]),
            Axiom::ReflexiveRole(_) => ("ReflexiveRole", vec![]),
            Axiom::IrreflexiveRole(_) => ("IrreflexiveRole", vec![]),
            Axiom::FunctionalRole(_) => ("FunctionalRole", vec![]),
            Axiom::InverseFunctionalRole(_) => ("InverseFunctionalRole", vec![]),
            Axiom::ClassAssertion { .. } => ("ClassAssertion", vec![]),
            Axiom::ObjectPropertyAssertion { .. } => ("ObjectPropertyAssertion", vec![]),
            Axiom::NegativeObjectPropertyAssertion { .. } => {
                ("NegativeObjectPropertyAssertion", vec![])
            }
            Axiom::SameIndividual(_) => ("SameIndividual", vec![]),
            Axiom::DifferentIndividuals(_) => ("DifferentIndividuals", vec![]),
            Axiom::DeclareClass(_) => ("DeclareClass", vec![]),
            Axiom::DeclareObjectProperty(_) => ("DeclareObjectProperty", vec![]),
            Axiom::DeclareNamedIndividual(_) => ("DeclareNamedIndividual", vec![]),
        };
        let concept_label = concepts
            .iter()
            .find_map(|c| cb_concept_blocker(*c, internal));
        return Some(match concept_label {
            Some(l) => format!("{kind}[{l}]"),
            None => kind.to_string(),
        });
    }
    None
}

/// EVERY out-of-fragment feature in `internal`, as a sorted set of short labels.
///
/// [`cb_eli_blocker`] reports only the FIRST blocker, which is enough to explain
/// one rejection but **cannot** answer "which fragment would cover this
/// ontology?" — a file whose first blocker is `All` may also carry `Max`, so
/// counting first-blockers over-credits every candidate fragment. This returns
/// the full set so fragment coverage can be computed by subset test.
///
/// Diagnostic only (`RUSTDL_CB_ELI_PROBE`); gates nothing. Labels are the same
/// vocabulary `cb_eli_blocker` uses: concept constructors (`Or`, `Not`, `All`,
/// `Min`, `Max`, `Nominal`, `Self`, `DKey`) and axiom kinds for the non-class
/// axioms (`SymmetricRole`, `FunctionalRole`, `ClassAssertion`, …).
#[must_use]
pub fn cb_fragment_features(internal: &InternalOntology) -> std::collections::BTreeSet<String> {
    let mut out = std::collections::BTreeSet::new();
    for ax in &internal.axioms {
        if is_cb_eli_axiom(ax, internal) {
            continue;
        }
        let (kind, concepts): (&str, Vec<ConceptId>) = match ax {
            Axiom::SubClassOf { sub, sup } => ("SubClassOf", vec![*sub, *sup]),
            Axiom::EquivalentClasses(m) => ("EquivalentClasses", m.clone()),
            Axiom::DisjointClasses(m) => ("DisjointClasses", m.clone()),
            Axiom::ObjectPropertyDomain { domain, .. } => ("ObjectPropertyDomain", vec![*domain]),
            Axiom::ObjectPropertyRange { range, .. } => ("ObjectPropertyRange", vec![*range]),
            other => (cb_axiom_kind(other), vec![]),
        };
        let mut found = false;
        for c in &concepts {
            let mut acc = std::collections::BTreeSet::new();
            cb_concept_features(*c, internal, &mut acc);
            found |= !acc.is_empty();
            out.extend(acc);
        }
        // A class axiom rejected with no offending constructor (or a non-class
        // axiom) is attributed to its axiom kind, so nothing is silently lost.
        if !found {
            out.insert(kind.to_string());
        }
    }
    out
}

/// Axiom-kind label for [`cb_fragment_features`] on non-class axioms.
fn cb_axiom_kind(ax: &Axiom) -> &'static str {
    match ax {
        Axiom::SubObjectPropertyOf { .. } => "SubObjectPropertyOf",
        Axiom::EquivalentObjectProperties(_) => "EquivalentObjectProperties",
        Axiom::DisjointObjectProperties(_) => "DisjointObjectProperties",
        Axiom::InverseObjectProperties(_, _) => "InverseObjectProperties",
        Axiom::TransitiveRole(_) => "TransitiveRole",
        Axiom::SymmetricRole(_) => "SymmetricRole",
        Axiom::AsymmetricRole(_) => "AsymmetricRole",
        Axiom::ReflexiveRole(_) => "ReflexiveRole",
        Axiom::IrreflexiveRole(_) => "IrreflexiveRole",
        Axiom::FunctionalRole(_) => "FunctionalRole",
        Axiom::InverseFunctionalRole(_) => "InverseFunctionalRole",
        Axiom::ClassAssertion { .. } => "ClassAssertion",
        Axiom::ObjectPropertyAssertion { .. } => "ObjectPropertyAssertion",
        Axiom::NegativeObjectPropertyAssertion { .. } => "NegativeObjectPropertyAssertion",
        Axiom::SameIndividual(_) => "SameIndividual",
        Axiom::DifferentIndividuals(_) => "DifferentIndividuals",
        Axiom::DisjointUnion { .. } => "DisjointUnion",
        _ => "Other",
    }
}

/// All out-of-fragment concept constructors under `c`, accumulated into `out`.
fn cb_concept_features(
    c: ConceptId,
    internal: &InternalOntology,
    out: &mut std::collections::BTreeSet<String>,
) {
    // The fillers count too: a `∀r.(A ⊔ B)` is BOTH All and Or, and a fragment-coverage
    // count that saw only the outermost would over-credit an ALC-without-disjunction engine.
    internal.concepts.any_subconcept(c, |expr| {
        let feature = match expr {
            ConceptExpr::Atomic(cid)
                if owl_dl_core::is_dkey_iri(internal.vocabulary.class_iri(*cid)) =>
            {
                "DKey"
            }
            ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Atomic(_)
            | ConceptExpr::And(_)
            | ConceptExpr::Some(..) => return false,
            ConceptExpr::Or(_) => "Or",
            ConceptExpr::Not(_) => "Not",
            ConceptExpr::All(..) => "All",
            ConceptExpr::Min(..) => "Min",
            ConceptExpr::Max(..) => "Max",
            ConceptExpr::Nominal(_) => "Nominal",
            ConceptExpr::SelfRestriction(_) => "Self",
        };
        out.insert(feature.to_string());
        false
    });
}

/// First out-of-fragment concept constructor under `c`, as a short label.
fn cb_concept_blocker(c: ConceptId, internal: &InternalOntology) -> Option<&'static str> {
    owl_dl_core::nesting::deep(|| match internal.concepts.get(c) {
        ConceptExpr::Top | ConceptExpr::Bot => None,
        ConceptExpr::Atomic(cid) => {
            owl_dl_core::is_dkey_iri(internal.vocabulary.class_iri(*cid)).then_some("DKey")
        }
        ConceptExpr::And(ops) => ops.iter().find_map(|op| cb_concept_blocker(*op, internal)),
        ConceptExpr::Some(_, body) => cb_concept_blocker(*body, internal),
        ConceptExpr::Or(_) => Some("Or"),
        ConceptExpr::Not(_) => Some("Not"),
        ConceptExpr::All(_, _) => Some("All"),
        ConceptExpr::Min(_, _, _) => Some("Min"),
        ConceptExpr::Max(_, _, _) => Some("Max"),
        ConceptExpr::Nominal(_) => Some("Nominal"),
        ConceptExpr::SelfRestriction(_) => Some("Self"),
    })
}

// ─── Top-down classification ─────────────────────────────────────
//
// The naive [`classify_internal_with_timeout`] tests `n²` ordered
// pairs. On hierarchies dominated by "this class is *not* subsumed
// by that one" pairs — the typical real-ontology shape — most
// queries return `false` after a full tableau call. Top-down
// classification (Tsarkov & Horrocks 2005) walks the partial
// hierarchy built so far, only testing candidates whose closure +
// already-confirmed subsumptions don't already settle the question.
//
// For an ontology of depth `d` and branching factor `b`, top-down
// does roughly `n × d × b` tableau calls instead of `n²` — a real
// reduction once `n` exceeds a few hundred. For SULO at `n = 17`
// the savings are modest; for SIO at `n = 1585` it's the difference
// between feasibility and not.
//
// This commit ships `classify_top_down_internal` + a public
// `classify_top_down` wrapper. The CLI doesn't surface it yet
// (intentional — perf comparison vs. the naive path happens in a
// follow-up). Tests confirm bit-identical `Classification` output
// on the existing in-tree test ontologies.

/// Top-down counterpart to [`classify`]. Tests pairs against an
/// incrementally-built partial hierarchy instead of the full
/// `n × n` matrix. See the module-level comment above this function
/// for the algorithmic shape.
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_top_down<A: ForIRI>(
    ontology: &SetOntology<A>,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    let source = crate::shared_model::Source::new(ontology);
    classify_top_down_source(&internal, source.as_ref(), None, None, Some(Instant::now()))
}

/// Top-down classifier with an optional per-pair tableau timeout
/// (same semantics as [`classify_with_timeout`]).
///
/// # Errors
///
/// See [`ReasonError`].
pub fn classify_top_down_with_timeout<A: ForIRI>(
    ontology: &SetOntology<A>,
    per_pair_timeout: std::time::Duration,
) -> Result<Classification, ReasonError> {
    let _on = owl_dl_saturation::InverseByDefault::enter(true);
    let internal = convert_ontology(ontology)?;
    let source = crate::shared_model::Source::new(ontology);
    classify_top_down_source(
        &internal,
        source.as_ref(),
        Some(per_pair_timeout),
        None,
        Some(Instant::now()),
    )
}

/// Returns true iff the ontology contains any `ABox` axiom. Cheap
/// scan over `internal.axioms` used to skip the `ABox` consistency
/// pre-check entirely on `TBox`-only inputs (e.g. GALEN), where
/// building `PreparedOntology` solely to consult `abox_verdict()`
/// is wasted work — the check would early-return `Unknown` on
/// empty `individuals` anyway. Microseconds even on the largest
/// corpus ontologies. See
/// `docs/superpowers/specs/2026-06-04-abox-consistency-check-design.md`
/// performance contract.
pub(crate) fn has_abox_axioms(internal: &owl_dl_core::ontology::InternalOntology) -> bool {
    internal.axioms.iter().any(|ax| {
        matches!(
            ax,
            owl_dl_core::ontology::Axiom::ClassAssertion { .. }
                | owl_dl_core::ontology::Axiom::ObjectPropertyAssertion { .. }
                | owl_dl_core::ontology::Axiom::NegativeObjectPropertyAssertion { .. }
                | owl_dl_core::ontology::Axiom::SameIndividual(_)
                | owl_dl_core::ontology::Axiom::DifferentIndividuals(_)
        )
    })
}

/// Explicit opt-in for an aggregate deadline on the bare per-pair path (see
/// `classify_top_down_internal`): `RUSTDL_AGGREGATE_DEADLINE_MS`, parsed as
/// `u64` milliseconds. When set to a positive value AND the caller supplied
/// no global deadline, it becomes the aggregate wall (`now + value_ms`); `0`
/// or absent leaves the bare path unbounded (the default — no silent cap).
/// Distinct from `RUSTDL_LABEL_CACHE_TIMEOUT_MS`, which scopes only the
/// per-class label-cache build deadline, not this aggregate.
fn aggregate_deadline_env_override() -> Option<u64> {
    std::env::var("RUSTDL_AGGREGATE_DEADLINE_MS")
        .ok()
        .and_then(|s| s.parse().ok())
}

/// Compute the effective deadline for a single probe from the two
/// deadline sources. Either source may be absent:
/// - If both are set, use the earlier (min) of `global` and
///   `now() + per_pair`.
/// - If only one is set, use it.
/// - If neither is set, return `None` (unbounded).
///
/// The per-pair term is re-evaluated at call time (`Instant::now()`)
/// so each probe gets a fresh budget even when called sequentially
/// (matches the existing `Instant::now() + timeout` pattern).
/// Whole milliseconds since `t`, saturating. One place so every phase line
/// item in [`ClassificationStats`] is computed identically.
#[inline]
fn elapsed_ms(t: Instant) -> u64 {
    u64::try_from(t.elapsed().as_millis()).unwrap_or(u64::MAX)
}

#[inline]
/// Per-class budget cap for the UNSAT PROBE, from `RUSTDL_UNSAT_PROBE_MS`.
/// Unset (the default) ⇒ `None` ⇒ the probe keeps exactly the pair budget and this
/// is inert.
///
/// Why a cap exists at all: `unsat_probe` runs one satisfiability probe per class,
/// each bounded by the PAIR budget, and on some ontologies not one of them
/// concludes — so the phase costs `n × per_pair` and then `tier_walk`, the phase
/// that actually computes the hierarchy, never runs. Measured on `ore_ont_934`
/// (108 classes): `unsat_probe` = 103,541 ms ≈ 108 × 1000 ms, `tier_walk` = 0, and
/// classify DNFs. At a 5 ms budget `unsat_probe` drops to 549 ms and the ontology
/// completes in 50.1 s with FP=0/MISSED=0 against an adjudicated Konclude oracle.
/// `ore_ont_10517` behaves the same way (DNF → 119.3 s, FP=0/MISSED=0).
///
/// Why PER-CLASS and not an aggregate phase budget: an aggregate deadline would
/// decide whichever classes happened to finish first, so the unsatisfiable set —
/// and therefore the output — would vary run to run. A per-class cap gives every
/// class the same budget and stays deterministic.
///
/// Soundness: a timed-out probe already defaults to "satisfiable", which is a sound
/// under-approximation (a class wrongly assumed satisfiable can only cost
/// entailments, never manufacture one). Shrinking the budget can therefore only
/// turn a found unsat into a MISS, never into a false subsumption.
///
/// # MEASURED NEGATIVE RESULT — this flag rescues NOTHING. Default OFF.
///
/// The mechanism works exactly as designed and buys nothing. On `ore_ont_934` with
/// the default 1000 ms pair budget, `RUSTDL_UNSAT_PROBE_MS=5` takes `unsat_probe`
/// from 73,807 ms to **556 ms (133×)** and `tier_walk` from 0 ms to 73,309 ms — the
/// phase really is unblocked, and it decides 27 subsumptions it previously never
/// reached. The ontology still DNFs, because `tier_walk` at ≥50 ms/pair cannot
/// finish either:
///
/// | config | `ore_ont_934` | `ore_ont_10517` |
/// |---|---|---|
/// | `--pair-timeout-ms 50`, cap off | DNF | DNF |
/// | `--pair-timeout-ms 50`, cap 5 | **DNF** | **DNF** |
/// | `--pair-timeout-ms 100`, cap 5 | DNF | DNF |
/// | `--pair-timeout-ms 5`, cap off | **50.0 s** | **118.8 s** |
///
/// So the recovery attributed to "`unsat_probe` starves `tier_walk`" comes from BOTH
/// phases being small, not from `unsat_probe` being cheap. Only the PAIR budget
/// moves the outcome; capping this phase alone changes which phase burns the wall
/// and nothing else. The hoped-for benefit — keep a generous pair budget for
/// completeness while making this phase cheap — **does not exist**, because the pair
/// budget that rescues these ontologies (5 ms) is far below any value at which the
/// cap would matter.
///
/// Kept as opt-in scaffolding (the `RUSTDL_WIDE_BODY_VARS` precedent) because it
/// isolates a phase cleanly for future measurement. **Do not re-propose it as a
/// recovery lever without new evidence.**
fn unsat_probe_cap() -> Option<std::time::Duration> {
    std::env::var("RUSTDL_UNSAT_PROBE_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .filter(|ms| *ms > 0)
        .map(std::time::Duration::from_millis)
}

/// #896: read what the run did about invalid wedge models into `stats`.
fn read_invalid_models(stats: &mut ClassificationStats, prepared: &PreparedOntology) {
    use std::sync::atomic::Ordering::Relaxed;
    let repair = &prepared.invalid_models;
    stats.wedge_invalid_classes = repair.classes.load(Relaxed);
    stats.wedge_invalid_pairs = repair.pairs.load(Relaxed);
    stats.wedge_invalid_undecided = repair.undecided.load(Relaxed);
    stats.wedge_invalid_refused = repair.refused.load(Relaxed);
}

/// #533: read the classify wedge's `ABox`-blind model counts into `stats`.
fn read_wedge_abox_blind(stats: &mut ClassificationStats, prepared: &PreparedOntology) {
    let (trusted, demoted) = prepared.wedge_abox_blind_counts();
    stats.wedge_abox_blind_models = trusted;
    stats.wedge_abox_demoted = demoted;
    stats.wedge_abox_blind = crate::report_wedge_abox_blind_enabled() && trusted > 0;
}

/// #608: read how many `TBox`-only individuals classify's probes left unseeded.
fn read_tbox_individuals_unseeded(stats: &mut ClassificationStats, prepared: &PreparedOntology) {
    let n = prepared.classify_unseeded_tbox_individuals();
    stats.tbox_individuals_unseeded_count = n;
    stats.tbox_individuals_unseeded = n > 0;
}

/// #214: the wedge will decide pairs blind to a non-trivial role hierarchy.
fn wedge_hierarchy_blind(prepared: &PreparedOntology) -> bool {
    crate::report_wedge_hierarchy_blind_enabled() && prepared.wedge_hierarchy_blind()
}

/// #353: clauses the wedge refuses, if reporting is on.
fn wedge_clauses_refused(prepared: &PreparedOntology) -> usize {
    if crate::report_wedge_clauses_refused_enabled() {
        prepared.wedge_clauses_refused()
    } else {
        0
    }
}

/// Record that class `i`'s per-class unsat probe was cut (deadline, node cap
/// or depth limit) and defaulted to "satisfiable" (#218). Call it directly after
/// the probe, on the probe's thread: it reads [`crate::last_probe_depth_capped`]
/// to keep a depth-limit cut apart from a timeout (#288). `no_verdict` marks the #462
/// signal: a deadline-free probe's `NoVerdict`, or (#475) any probe whose saturation
/// stalled. It is counted in `no_verdict_pairs` and marked whatever
/// `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE` says, and never as a depth-cap cut.
///
/// `invalid`: the class was open because its wedge model is no model (#896). That cut is
/// always marked too: the flag restores what was silent before #218, not this.
fn record_cut_probe(
    cut: &std::sync::Mutex<Vec<CutProbe>>,
    i: usize,
    no_verdict: bool,
    invalid: bool,
) {
    // A #462 `NoVerdict` (deadline-free, or a #475 stall) is always marked, whatever the flag says: it is
    // counted in `no_verdict_pairs`, which must stay within `timed_out_pairs` so that
    // `incomplete` is set with it (the JSON docs promise that). There is no older
    // behaviour to keep: before #462 such a probe aborted classify.
    let mark = no_verdict || invalid || crate::unsat_probe_cut_incomplete_enabled();
    if mark {
        let depth_capped = !no_verdict && crate::last_probe_depth_capped();
        cut.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(CutProbe {
                class: i,
                depth_capped,
                no_verdict,
                mark,
            });
    }
}

/// #896: class `i` was refused its probe, so no engine's depth cap had a part in it.
fn record_refused_probe(cut: &std::sync::Mutex<Vec<CutProbe>>, i: usize) {
    cut.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(CutProbe {
            class: i,
            depth_capped: false,
            no_verdict: false,
            mark: true,
        });
}

/// One cut per-class unsat probe (see [`record_cut_probe`]).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct CutProbe {
    class: usize,
    depth_capped: bool,
    no_verdict: bool,
    /// Whether `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE` records it as a `(c, c)` marker.
    mark: bool,
}

/// Fold cut unsat probes into the incompleteness signal (#218). A cut probe
/// left a possibly-unsatisfiable class reported satisfiable, so the result is
/// not complete. Each is recorded as a `(c, c)` marker, the same shape the
/// global-deadline bail uses for "this class is undecided", which keeps the
/// `undecided_pairs().len() == timed_out_pairs` invariant.
fn flag_cut_probes(cut: std::sync::Mutex<Vec<CutProbe>>, stats: &mut ClassificationStats) {
    let mut cut = cut
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cut.sort_unstable();
    for p in cut {
        stats.no_verdict_pairs += usize::from(p.no_verdict);
        if p.mark {
            let c = u32::try_from(p.class).expect("class index fits in u32");
            stats.timed_out_pairs += 1;
            stats.cut_unsat_probes += 1;
            stats.depth_capped_pairs += usize::from(p.depth_capped);
            stats.timed_out_pair_ids.push((c, c));
        }
    }
}

/// Independent of the initial unsat probe and pair budgets. Zero removes
/// only the per-class limit, never the global classification deadline.
fn wedge_recheck_budget() -> Option<std::time::Duration> {
    let ms = std::env::var("RUSTDL_WEDGE_RECHECK_MS")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(50);
    (ms != 0).then(|| std::time::Duration::from_millis(ms))
}

fn recheck_class(
    prepared: &PreparedOntology,
    id: owl_dl_core::ClassId,
    global_deadline: Option<Instant>,
    budget: Option<std::time::Duration>,
) -> Result<Option<bool>, ReasonError> {
    let _cap = crate::single_query_node_cap();
    let query = |pool: &mut ConceptPool| pool.atomic(id);
    match effective_deadline(global_deadline, budget) {
        Some(d) if Instant::now() >= d => Ok(None),
        Some(d) => prepared.decide_deep_with_deadline(d, query),
        None => prepared.decide_query_raw(query).map(|r| r.0),
    }
}

/// The per-class budget the unsat probe should use: the pair budget, capped by
/// [`unsat_probe_cap`] when set.
fn unsat_probe_budget(per_pair: Option<std::time::Duration>) -> Option<std::time::Duration> {
    match (per_pair, unsat_probe_cap()) {
        (Some(t), Some(c)) => Some(t.min(c)),
        (None, Some(c)) => Some(c),
        (t, None) => t,
    }
}

/// Write the per-class pseudo-model root labels to `path` (`RUSTDL_DUMP_LABELS`).
///
/// Diagnostic only — never called unless the env var is set, and it reads the
/// cache without touching it, so no verdict can change. Exists to answer the
/// merged-refuter go/no-go offline: the label cache is `n` independent wedge
/// runs, and the question is whether `k ≪ n` of those models refute the same
/// pairs. Since `labels(C) ∋ C`, model `E` refutes `(C,D)` whenever
/// `C ∈ labels(E)` and `D ∉ labels(E)`, so the coverage curve is computable
/// from this dump alone.
///
/// It also emits the EL saturation closure per class, keyed by the SAME indices,
/// so the two bounds can be compared directly. The closure is a LOWER bound
/// (entailed subsumers) and the labels an UPPER bound (model candidates); the
/// gap between them is what a per-class wedge search buys over the shared
/// fixpoint, and sizing that gap is the next go/no-go
/// (`docs/2026-08-16-merged-refuter-go-no-go.md`).
///
/// Format, one line per class: `<idx> sat <label-idx>...` / `<idx> unsat` /
/// `<idx> noverdict`, then a `#closure` section with `<idx> <subsumer-idx>...`.
///
/// INDEX SPACES (they differ — see `ReportedClasses`). The `<idx>` of the
/// `#labels`, `#times` and `#closure` sections is a REPORT POSITION; every
/// `<label-idx>` / `<subsumer-idx>` and the `#tainted` index are raw `ClassId`
/// indices. A `DKey` in the vocabulary makes the two disagree, so do not join
/// the sections on the bare number.
/// Failure to write is reported and otherwise ignored — a diagnostic must not
/// abort a classify.
fn dump_label_cache(
    cache: &[crate::LabelOracle],
    closure: &owl_dl_saturation::Subsumers,
    times: &[std::sync::atomic::AtomicU64],
    tainted: &[bool],
    reported: &ReportedClasses,
    n: usize,
    path: &std::path::Path,
) {
    use std::fmt::Write as _;
    use std::io::Write as _;
    let mut out = String::new();
    for (i, o) in cache.iter().enumerate() {
        match o {
            crate::LabelOracle::Sat { labels, .. } => {
                let mut ids: Vec<u32> = labels
                    .iter()
                    .copied()
                    .map(owl_dl_core::ClassId::index)
                    .collect();
                ids.sort_unstable();
                let _ = write!(out, "{i} sat");
                for id in ids {
                    let _ = write!(out, " {id}");
                }
                out.push('\n');
            }
            crate::LabelOracle::Unsat { .. } => {
                let _ = writeln!(out, "{i} unsat");
            }
            crate::LabelOracle::NoVerdict | crate::LabelOracle::Invalid(_) => {
                let _ = writeln!(out, "{i} noverdict");
            }
        }
    }
    out.push_str("#tainted\n");
    for (i, t) in tainted.iter().enumerate() {
        if *t {
            let _ = writeln!(out, "{i}");
        }
    }
    out.push_str("#times\n");
    for (i, t) in times.iter().enumerate() {
        let _ = writeln!(out, "{i} {}", t.load(std::sync::atomic::Ordering::Relaxed));
    }
    out.push_str("#closure\n");
    for i in 0..n {
        let cid = reported.class_id(i);
        let mut ids: Vec<u32> = closure
            .subsumers_of(cid)
            .into_iter()
            .map(owl_dl_core::ClassId::index)
            .collect();
        ids.sort_unstable();
        let _ = write!(out, "{i}");
        for id in ids {
            let _ = write!(out, " {id}");
        }
        out.push('\n');
    }
    match std::fs::File::create(path).and_then(|mut f| f.write_all(out.as_bytes())) {
        Ok(()) => eprintln!("label dump: {} classes -> {}", cache.len(), path.display()),
        Err(e) => eprintln!("label dump failed ({}): {e}", path.display()),
    }
}

fn effective_deadline(
    global: Option<Instant>,
    per_pair: Option<std::time::Duration>,
) -> Option<Instant> {
    match (global, per_pair) {
        (Some(gd), Some(t)) => Some(gd.min(Instant::now() + t)),
        (Some(gd), None) => Some(gd),
        (None, Some(t)) => Some(Instant::now() + t),
        (None, None) => None,
    }
}

/// A `per_pair_timeout` meaning "no time limit on any probe". `None` also sets no
/// limit on the tier walk, but keeps a 200 ms limit on each probe of the
/// defined-superclass sweep and the label-driven same-tier pass. This value
/// removes that limit too (the CLI passes it for `--pair-timeout-ms 0`). Global
/// deadlines, node caps and depth caps still apply. Only the top-down entry points
/// ([`classify_with_budget`], [`classify_top_down_with_timeout`],
/// [`classify_with_timeout`]) accept it.
pub const UNBOUNDED_PAIR_TIMEOUT: std::time::Duration = std::time::Duration::MAX;

/// The sweep's per-probe limit when the caller passes no per-pair limit.
const DEFAULT_SWEEP_BUDGET: std::time::Duration = std::time::Duration::from_millis(200);

/// Split a requested per-pair limit into (tier-walk limit, sweep limit).
/// [`UNBOUNDED_PAIR_TIMEOUT`] becomes `None` for both, so it never reaches an
/// `Instant + Duration` (which would overflow).
fn pair_budgets(
    requested: Option<std::time::Duration>,
) -> (Option<std::time::Duration>, Option<std::time::Duration>) {
    match requested {
        Some(UNBOUNDED_PAIR_TIMEOUT) => (None, None),
        Some(t) => (Some(t), Some(t)),
        None => (None, Some(DEFAULT_SWEEP_BUDGET)),
    }
}

pub(crate) fn classify_top_down_internal(
    internal: &InternalOntology,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
) -> Result<Classification, ReasonError> {
    classify_top_down_source(
        internal,
        None,
        per_pair_timeout,
        global_deadline,
        Some(Instant::now()),
    )
}

/// [`classify_top_down_internal`] with the ontology that `internal` was converted from, for
/// the callers that have it (`RUSTDL_SHARED_MODEL`, see [`crate::shared_model`]). `began`: when
/// the command did, which may have a second try now ([`mod@crate::second_try`]). `None` if another
/// run follows where this one leaves consistency undetermined.
fn classify_top_down_source(
    internal: &InternalOntology,
    source: Option<&crate::shared_model::Source<'_>>,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    began: Option<Instant>,
) -> Result<Classification, ReasonError> {
    let mut c =
        classify_top_down_tiers(internal, source, per_pair_timeout, global_deadline, began)?;
    // A second try that found an inconsistency has set its own.
    let late = c.stats.shared_model.take();
    c.stats.shared_model =
        (source.and_then(crate::shared_model::Source::stats)).map(|asked| late.unwrap_or(asked));
    Ok(c)
}

fn classify_top_down_tiers(
    internal: &InternalOntology,
    source: Option<&crate::shared_model::Source<'_>>,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    began: Option<Instant>,
) -> Result<Classification, ReasonError> {
    let started = began.map(Started::since);
    let settled = |run, internal: &InternalOntology| match &started {
        Some(started) => settled(run, internal, started, global_deadline),
        None => run.0,
    };
    // One for both runs: what the first has no time for, the second does not try.
    let _inverse = owl_dl_saturation::InverseDeadline::enter(global_deadline);
    let Some((weak, full)) = crate::complex_disjoint::tiers(internal) else {
        let run = classify_top_down_internal_capturing(
            internal,
            source,
            per_pair_timeout,
            global_deadline,
            None,
        )?;
        return Ok(settled(run, internal));
    };
    // #613: the weaker clause set first, with the caller's budgets: main's answers.
    let (w, w_cut) = classify_top_down_internal_capturing(
        &weak,
        source,
        per_pair_timeout,
        global_deadline,
        None,
    )?;
    if w.stats.inconsistent {
        return Ok(w);
    }
    // Then the full clause set under its own budget, inside the caller's deadline.
    let Some(f_deadline) = crate::complex_disjoint::full_run_deadline(global_deadline) else {
        let mut w = settled((w, w_cut), &weak);
        w.stats.complex_disjoint_unverified = usize::from(!w.stats.inconsistent);
        return Ok(w);
    };
    // A full tier that fails (an internal limit) must not discard the weaker
    // tier's answer: keep it, counted.
    if let Ok(run) = classify_top_down_internal_capturing(
        &full,
        source,
        per_pair_timeout,
        Some(f_deadline),
        None,
    ) {
        let f = settled(run, &full);
        let mut w = w;
        if w_cut.is_some() && !f.stats.consistency_undetermined {
            // What satisfies the full clause set satisfies the weaker one.
            w.stats.take_consistency_from(&f.stats);
        }
        let requirements = if w.unsatisfiable_idxs.is_empty() && f.unsatisfiable_idxs.is_empty() {
            HashMap::new()
        } else {
            required_by(internal, &ReportedClasses::collect(internal))
        };
        return Ok(merge_complex_disjoint_tiers(w, f, requirements));
    }
    let mut w = settled((w, w_cut), &weak);
    if !w.stats.inconsistent {
        w.stats.complex_disjoint_unverified = w.stats.complex_disjoint_unverified.max(1);
    }
    Ok(w)
}

/// #613: whether a run left any verdict undecided (a cut pair or probe, a cut
/// preparation, or an undetermined consistency check).
pub(crate) fn classification_cut(stats: &ClassificationStats) -> bool {
    stats.wedge_refire_cut
        || stats.saturation_inverse_late
        || stats.timed_out_pairs > 0
        || stats.prep_timed_out
        || stats.consistency_undetermined
}

/// If C requires a D witness, an empty D implies an empty C. This is
/// *not* a subsumption edge. Read only positive requirements from the
/// converted axioms, never edges or labels of a candidate model.
fn required_by(
    internal: &InternalOntology,
    reported: &ReportedClasses,
) -> HashMap<usize, Vec<usize>> {
    let pool = &internal.concepts;
    let position = |id| match pool.get(id) {
        ConceptExpr::Atomic(c) => reported.report_pos(*c),
        _ => None,
    };
    let mut users = HashMap::<usize, Vec<usize>>::new();
    let mut add = |sub, sup| {
        let Some(source) = position(sub) else { return };
        // Inside a filler every conjunct needs the same witness, so a name
        // there is required too. At the top it is an ordinary superclass.
        let mut pending = vec![(sup, false)];
        while let Some((id, in_filler)) = pending.pop() {
            match pool.get(id) {
                ConceptExpr::And(parts) => {
                    pending.extend(parts.iter().map(|&part| (part, in_filler)));
                }
                ConceptExpr::Some(_, filler) | ConceptExpr::Min(1.., _, filler) => {
                    pending.push((*filler, true));
                }
                _ if in_filler => {
                    if let Some(target) = position(id) {
                        users.entry(target).or_default().push(source);
                    }
                }
                _ => {}
            }
        }
    };
    for ax in &internal.axioms {
        match ax {
            Axiom::SubClassOf { sub, sup } => add(*sub, *sup),
            Axiom::EquivalentClasses(members) => {
                // Named peers are already related by the hierarchy.
                if let Some(&name) = members.iter().find(|&&id| position(id).is_some()) {
                    for &sup in members {
                        add(name, sup);
                    }
                }
            }
            _ => {}
        }
    }
    users
}

/// Spread the empty classes to those that require one as a filler
/// ([`required_by`]) and down the entailment rows. A proof that a filler is empty
/// holds whichever engine found it. `rows_reach_empty` asks for the row scan
/// even when no requirement is left to apply.
fn close_empty_classes(
    internal: &InternalOntology,
    reported: &ReportedClasses,
    entailed: &mut EntailmentMatrix,
    unsat: &mut HashSet<usize>,
    n: usize,
    rows_reach_empty: bool,
) {
    if unsat.is_empty() {
        return;
    }
    let requirements = required_by(internal, reported);
    let unapplied = requirements.iter().any(|(filler, sources)| {
        unsat.contains(filler) && sources.iter().any(|i| !unsat.contains(i))
    });
    if unapplied || rows_reach_empty {
        close_unsatisfiable(entailed, unsat, n, requirements);
    }
}

fn close_unsatisfiable(
    entailed: &mut EntailmentMatrix,
    unsat: &mut HashSet<usize>,
    n: usize,
    mut requirements: HashMap<usize, Vec<usize>>,
) {
    // `i ⊑ j` and `j` unsatisfiable make `i` unsatisfiable: close that, so a pair
    // united from one run and an unsat class from the other agree.
    // A newly empty subclass can itself be a required filler (#754, #765).
    let mut pending: Vec<_> = requirements
        .keys()
        .filter(|i| unsat.contains(i))
        .copied()
        .collect();
    loop {
        while let Some(filler) = pending.pop() {
            if let Some(sources) = requirements.remove(&filler) {
                for source in sources {
                    if unsat.insert(source) {
                        pending.push(source);
                    }
                }
            }
        }
        let newly: Vec<usize> = (0..n)
            .filter(|i| !unsat.contains(i))
            .filter(|&i| {
                entailed
                    .row_ascending(i)
                    .into_iter()
                    .any(|j| j != i && unsat.contains(&j))
            })
            .collect();
        if newly.is_empty() {
            break;
        }
        if !requirements.is_empty() {
            pending.extend(newly.iter().copied());
        }
        unsat.extend(newly);
    }
    // Unsatisfiable rows are elided (the `entails` invariant).
    for &i in unsat.iter() {
        for j in entailed.row_ascending(i) {
            entailed.remove(i, j);
        }
    }
}

/// #613: combine the weaker run `w` (no complex-disjointness fallback) with the full
/// run `f`. Both runs' positives are sound for the ontology: `f`'s because its clause
/// set is the ontology's, `w`'s because its clause set is weaker (a subset of the
/// constraints). So an inconsistency either run found stands, and the positives are
/// united. A `Sat` (a refuted pair) is trusted from `f` only: when `f` was cut, `w`'s
/// stats (its completeness signals) are kept and the cut is counted in
/// `complex_disjoint_unverified`. Labels are never mixed: the union is over decided
/// pairs, not over model labels.
fn merge_complex_disjoint_tiers(
    w: Classification,
    f: Classification,
    requirements: HashMap<usize, Vec<usize>>,
) -> Classification {
    if f.stats.inconsistent {
        return f;
    }
    if w.stats.inconsistent || w.classes != f.classes {
        let mut w = w;
        w.stats.complex_disjoint_unverified = w.stats.complex_disjoint_unverified.max(1);
        return w;
    }
    let f_cut = classification_cut(&f.stats);
    let unverified = if f_cut {
        f.stats.timed_out_pairs.max(1)
    } else {
        0
    };
    let (mut base, other) = if f_cut { (w, f) } else { (f, w) };
    let n = base.classes.len();
    base.unsatisfiable_idxs
        .extend(other.unsatisfiable_idxs.iter().copied());
    for i in 0..n {
        if base.unsatisfiable_idxs.contains(&i) {
            continue;
        }
        if !other.unsatisfiable_idxs.contains(&i) {
            for j in other.entailed.row_ascending(i) {
                base.entailed.insert(i, j);
            }
        }
    }
    // The union of the rows can empty a class that neither run marked, and the
    // classes requiring it with it.
    close_unsatisfiable(
        &mut base.entailed,
        &mut base.unsatisfiable_idxs,
        n,
        requirements,
    );
    base.stats.complex_disjoint_unverified = unverified;
    base.direct_index = std::sync::OnceLock::new();
    // Rows were just edited; only the closure below may re-establish transitivity.
    base.skip_covered_supers = false;
    base.close_matrix();
    base
}

/// [`classify_top_down_internal`], also handing back the model of the inconsistency
/// pre-check's `ABox`-seeded wedge (route 2) when that wedge answered `Sat` (#430).
///
/// Realize reuses it as its pseudo-model witness instead of building a second one.
/// `capture` is left untouched on every other outcome, so `None` there means "no
/// model": the pre-check did not run, its wedge stalled or found a clash, or
/// classify returned before it. Plain `classify` passes `None` and is unchanged.
#[allow(clippy::too_many_lines)]
pub(crate) fn classify_top_down_internal_capturing(
    internal: &InternalOntology,
    source: Option<&crate::shared_model::Source<'_>>,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    capture: Option<&mut Option<crate::WedgeWitness>>,
) -> Result<(Classification, Option<PrecheckCut>), ReasonError> {
    // Opt-in census diagnostic for the CB Horn-ELHI gate (milestone 1 —
    // deliberately the gate's ONLY caller; nothing dispatches on it). stderr,
    // unbuffered, printed BEFORE any classification work so a `timeout`-killed
    // run still yields the line.
    if std::env::var_os("RUSTDL_CB_ELI_PROBE").is_some() {
        match cb_eli_blocker(internal) {
            None => eprintln!("cb-eli-eligible: true tbox_only=true feats="),
            Some(blocker) => {
                let tbox_only = cb_eli_eligible_tbox_only(internal);
                let feats: Vec<String> = cb_fragment_features(internal).into_iter().collect();
                eprintln!(
                    "cb-eli-eligible: false blocker={blocker} tbox_only={tbox_only} feats={}",
                    feats.join(",")
                );
            }
        }
    }
    with_classify_stats(internal, || {
        classify_top_down_internal_impl(
            internal,
            source,
            per_pair_timeout,
            global_deadline,
            capture,
        )
    })
}

/// Classify `internal`, whose rules cannot add a class subsumption unless they make it
/// inconsistent, through `plain`, the classification without the rules. The caller has run the
/// inconsistency pre-check on `internal`; what it left open stays reported.
fn classify_beside_rules(
    internal: &InternalOntology,
    closure: &owl_dl_saturation::Subsumers,
    global_deadline: Option<Instant>,
    plain: impl FnOnce() -> Result<Classification, ReasonError>,
) -> Result<Classification, ReasonError> {
    let mut inconsistent = crate::abox_check_enabled()
        && matches!(
            crate::abox_check::check(&crate::build_abox_check_inputs(internal).as_inputs(closure)),
            crate::abox_check::AboxVerdict::Inconsistent { .. }
        );
    let data = if inconsistent {
        crate::FastPathDataVerify::NotRun
    } else {
        crate::fast_path_data_count_verify(internal, closure, global_deadline)
    };
    inconsistent |= data == crate::FastPathDataVerify::Inconsistent;
    if inconsistent {
        let classes = ReportedClasses::collect(internal).iris().to_vec();
        let index = classes.iter().cloned().zip(0..).collect();
        return Ok(classify_inconsistent(
            classes,
            index,
            analyze_fragment(internal),
        ));
    }
    if data == crate::FastPathDataVerify::Consistent {
        crate::clear_consistency_trusted_wedge();
    }
    // The run without the rules reports on its own consistency through the same thread-local
    // signals. Consistency WITH the rules rests on the pre-check, so its signals are kept.
    let undetermined = crate::take_consistency_undetermined();
    let trusted = crate::take_consistency_trusted_wedge();
    // #918: what satisfies the rules too satisfies the rest: one check is enough.
    let mut c = {
        let passed = matches!(
            data,
            crate::FastPathDataVerify::Consistent | crate::FastPathDataVerify::Trusted
        );
        let _passed = passed.then(crate::case_split_limit::passed);
        plain()?
    };
    // A model of the rest need not satisfy the rules.
    crate::set_consistency_verified(false);
    if trusted {
        crate::mark_consistency_trusted_wedge();
    }
    if undetermined {
        crate::mark_consistency_undetermined();
    }
    c.stats.consistency_probe_gave_up |= data == crate::FastPathDataVerify::GaveUp;
    Ok(c)
}

/// The body of [`classify_top_down_internal`]. Separated for the same reason as
/// [`classify_internal_with_timeout_impl`]: several return paths, one place to
/// stamp `stats.dropped`.
fn classify_top_down_internal_impl(
    internal: &InternalOntology,
    source: Option<&crate::shared_model::Source<'_>>,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    capture: Option<&mut Option<crate::WedgeWitness>>,
) -> Result<Classification, ReasonError> {
    let (per_pair_timeout, sweep_budget) = pair_budgets(per_pair_timeout);
    // Phase 2a recon: top-level classify wall, used to derive
    // tier_walk_wall_ms = total - (label_cache + snapshot_build + replay).
    let classify_start = std::time::Instant::now();
    // RSS probe: entry — post-convert_ontology baseline.
    crate::rss_probe::probe("entry");
    // `reported` carries the report-position ↔ `ClassId` bijection — the two
    // are NOT interchangeable (see `ReportedClasses`).
    let reported = ReportedClasses::collect(internal);
    let classes: Vec<String> = reported.iris().to_vec();
    let n = reported.len();
    let index: HashMap<String, usize> = classes
        .iter()
        .enumerate()
        .map(|(i, iri)| (iri.clone(), i))
        .collect();

    // Aggregate-deadline OPT-IN (deadline-honoring fix, 2026-07-12; scoped
    // down in review round 1): the per-pair-only entry points
    // (`classify_top_down_with_timeout` / `classify_with_timeout`) bound each
    // PAIR by `per_pair` but establish no AGGREGATE wall — on a pathological
    // ontology (e.g. `ore_ont_10080`, n=3533) the label-cache build, the tier
    // walk, and the defined-sup sweep can each run unbounded in total,
    // hanging a full-corpus run for 40+ minutes.
    //
    // We deliberately do NOT synthesize an aggregate deadline automatically
    // on this bare path: doing so would silently cap the CLI `classify`
    // default, `owl-dl-bench`, and the closure-diff fixtures, cutting
    // legitimately-slow-but-completable ontologies (e.g. ore-15672, n≈83,
    // historically 29–138 s — an `n × per_pair` estimate of ≈16.6 s would
    // turn its confirmable subsumptions into new MISSED) for a benefit the
    // matrix already gets by explicitly threading `--global-timeout-s`
    // (see `owl-dl-bench` `rustdl_vs_oracle` → `classify_with_budget`).
    // So the BARE path stays exactly as before this branch: unbounded when
    // no global deadline is supplied.
    //
    // `RUSTDL_AGGREGATE_DEADLINE_MS` is an explicit OPT-IN: when set (and
    // non-zero) and no global deadline was supplied by the caller, it becomes
    // the aggregate wall (`now + value_ms`). This makes bounding available
    // without a code change, but never silently on. `0` (or absent) leaves
    // the bare path unbounded. It is intentionally distinct from
    // `RUSTDL_LABEL_CACHE_TIMEOUT_MS`, which scopes only the PER-CLASS
    // label-cache build deadline.
    let global_deadline = match (per_pair_timeout, global_deadline) {
        (Some(_), None) => match aggregate_deadline_env_override() {
            Some(ms) if ms > 0 => Some(classify_start + std::time::Duration::from_millis(ms)),
            _ => None,
        },
        (_, gd) => gd,
    };
    // For the saturations below that have no deadline of their own.
    let _inverse = owl_dl_saturation::InverseDeadline::enter(global_deadline);

    // Deadline-bounded PREP (`RUSTDL_PREP_DEADLINE`, default OFF). Without the
    // flag this is verbatim `saturate(internal)`; with it, and only when a
    // global deadline is actually active, the fixpoint is abandoned at the
    // deadline and the PARTIAL closure is read off as a sound, explicitly
    // INCOMPLETE hierarchy. See `crate::prep_deadline_enabled` for the measured
    // motivation (77 of 252 DNF ontologies burned ≥ 10 s against a 1 ms budget).
    // Gated on the SAME predicate as `budget_origin`, and it must be: bounding
    // saturation against a budget that uninterruptible parse+conversion has
    // already consumed yields an instantly-abandoned fixpoint and a near-empty
    // hierarchy, having paid the full prep wall. Once the budget is blown, run
    // the fixpoint unbounded — see `prep_bounding_active`.
    let prep_deadline = match global_deadline {
        Some(gd)
            if crate::prep_deadline_enabled()
                && (crate::hard_global_deadline_enabled() || Instant::now() < gd) =>
        {
            Some(gd)
        }
        _ => None,
    };
    let t_saturate = Instant::now();
    let (closure, sat_aborted) = match prep_deadline {
        None => (saturate(internal), false),
        Some(_) => owl_dl_saturation::saturate_with_deadline(internal, prep_deadline),
    };
    // Phase line item, MEASURED (not derived): see the doc comment on
    // `ClassificationStats::tier_walk_wall_ms` for why every phase now carries
    // its own timer instead of one residual absorbing them all.
    let saturate_ms = elapsed_ms(t_saturate);
    // RSS probe: after EL closure / saturation.
    crate::rss_probe::probe("after_saturate");

    // #162 MONOTONICITY: if the abort left NOTHING usable, returning it is strictly
    // worse than not having bounded prep at all — the caller paid the wall and got 0
    // rows, where a smaller (already-blown) budget would have run prep unbounded and
    // returned the complete answer. Retry unbounded instead. This cannot lose
    // entailments: it replaces an empty partial closure with the full one.
    let (closure, sat_aborted, prep_empty_retry) = if sat_aborted
        && !crate::hard_global_deadline_enabled()
        && !closure_yields_something(&reported, &closure)
    {
        (saturate(internal), false, true)
    } else {
        (closure, sat_aborted, false)
    };

    if sat_aborted {
        // The fixpoint was abandoned but left usable edges. Every derived edge is
        // still entailed, so read the partial closure off and flag it incomplete.
        return Ok(classify_prep_timeout(
            internal, &reported, &index, &closure, "saturate",
        ));
    }

    // `RUSTDL_UNREAD_ROLES`: the caller would not use the result, so it need not wait for it.
    if source.is_some_and(|source| source.finds_empty(&closure)) {
        return Err(ReasonError::NoVerdict);
    }

    let t_precheck = Instant::now();
    // Sound KB-level inconsistency pre-check (`RUSTDL_CLASSIFY_INCONSISTENCY`,
    // default OFF). Placed BEFORE the fast-path branch so both dispatch arms —
    // the saturation fast path and the hybrid path — are covered by one call
    // site. See `classify_inconsistency_precheck`: it tests that `⊤` is
    // unsatisfiable, NOT that every named class is (the latter is not an
    // inconsistency signal). This is the fix for `classify --json family.ofn`
    // reporting `"consistent": true` where `rustdl consistent` reports
    // `inconsistent`.
    let mut wedge_cache = None;
    let listed = internal.beside.is_some() && !internal.beside_except.is_empty();
    let mut own_model = None;
    let mut model = capture.or_else(|| listed.then_some(&mut own_model));
    if crate::classify_inconsistency_enabled()
        && crate::classify_inconsistency_precheck_capturing(
            internal,
            &closure,
            global_deadline,
            &mut wedge_cache,
            model.as_deref_mut(),
        )
    {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("classify: KB inconsistent (pre-check)");
        }
        return Ok(classify_inconsistent(
            classes,
            index,
            analyze_fragment(internal),
        ));
    }

    // SWRL rules that say nothing about classes in a consistent ontology: classify it
    // without them (`InternalOntology::beside_rules()`).
    if let Some(plain) = internal.beside_rules() {
        return classify_beside_rules(internal, &closure, global_deadline, || {
            classify_top_down_internal_impl(plain, source, per_pair_timeout, global_deadline, None)
        });
    }
    // They may add superclasses to the classes that list individuals. Look for a model of
    // everything that shows they do not, and only else classify with the rules.
    if listed
        && let (Some(plain), Some(model)) =
            (&internal.beside, model.as_deref().and_then(Option::as_ref))
        && !model.1.wedge_model_non_equality_block
    {
        let mut c = classify_beside_rules(internal, &closure, global_deadline, || {
            classify_top_down_internal_impl(plain, source, per_pair_timeout, global_deadline, None)
        })?;
        if c.stats.inconsistent {
            return Ok(c);
        }
        let position = |id| {
            let at = reported.report_pos(id)?;
            c.index.get(&reported.iris[at])
        };
        let known = |sub, sup| match (position(sub), position(sup)) {
            (Some(&sub), Some(&sup)) => c.entails(sub, sup),
            _ => false,
        };
        let refuted = crate::rules_last::listed_classes_unchanged(
            internal,
            model,
            &reported.ids,
            known,
            global_deadline,
        );
        if let Some(refuted) = refuted {
            *c.stats.prunes_of(crate::LabelOrigin::Wedge) += refuted;
            return Ok(c);
        }
    }

    // Pure-EL path: the closure is complete; reuse the naive
    // classifier's fast path. Top-down only earns its complexity on
    // hybrid inputs where the tableau actually runs.
    //
    // Phase 2b / Phase D10: dispatch ontologies in the SATURATOR's complete
    // fragment to the saturation fast path (see `saturator_complete_fragment`
    // — NOT clausal-Horn; the latter silently mis-classified Horn-but-not-EL
    // ∀ inputs). See spec §5 + docs/phase2a-recon.md. Gated by
    // RUSTDL_HORN_SHORTCIRCUIT.
    if saturation_fast_path_admits(internal) {
        // Skip the `ABox` check entirely on `ABox`-free inputs — `abox_check`
        // itself would early-return `Unknown` on empty `individuals` (no
        // clash is possible without individuals, by construction). The
        // `has_abox_axioms` scan below is an O(n) walk over the axiom list,
        // microseconds even on GALEN.
        if crate::abox_check_enabled() && has_abox_axioms(internal) {
            // Build ONLY what abox_check reads, reusing the closure the caller
            // already computed — the full `PreparedOntology` built here previously
            // was discarded immediately (this branch either returns
            // `classify_inconsistent` or falls through to `classify_pure_el`, and
            // neither uses it). Measured 0.62 s / 185 MB on `ore_ont_1043`.
            let owned = crate::build_abox_check_inputs(internal);
            let verdict = crate::abox_check::check(&owned.as_inputs(&closure));
            if let crate::abox_check::AboxVerdict::Inconsistent { reason } = &verdict {
                if std::env::var_os("RUSTDL_TRACE").is_some() {
                    eprintln!("abox_check: inconsistent — {reason:?}");
                }
                return Ok(classify_inconsistent(
                    classes,
                    index,
                    analyze_fragment(internal),
                ));
            }
        }
        // #730: the consistency probe below never runs on this path, so a wedge `Sat`
        // the pre-check trusted on an `ABox` that counts data values is checked here.
        let data_verify = crate::fast_path_data_count_verify(internal, &closure, global_deadline);
        if data_verify == crate::FastPathDataVerify::Inconsistent {
            return Ok(classify_inconsistent(
                classes,
                index,
                analyze_fragment(internal),
            ));
        }
        let precheck_ms = elapsed_ms(t_precheck);
        let mut h = classify_pure_el(
            internal,
            &reported,
            &index,
            &closure,
            analyze_fragment(internal),
        );
        // #688: an aborted saturation returned through `classify_prep_timeout`
        // above, so this closure is a complete, transitive fixpoint.
        // Not if `RUSTDL_SAT_INVERSE` ran out of time.
        if !closure.inverse_late() {
            h.mark_rows_transitive();
        }
        // The fast path runs only two of the phases, but it must still report
        // them: before this it printed an all-zero breakdown, so a pure-EL run
        // that spent 15 s in saturation looked like it spent nothing anywhere.
        h.stats.saturate_wall_ms = saturate_ms;
        h.stats.precheck_wall_ms = precheck_ms;
        h.stats.prep_empty_retry = prep_empty_retry;
        h.stats.unattributed_wall_ms = elapsed_ms(classify_start)
            .saturating_sub(saturate_ms)
            .saturating_sub(precheck_ms);
        apply_fast_path_data_verify(&mut h, data_verify);
        return Ok(h);
    }

    let precheck_ms = elapsed_ms(t_precheck);

    // RSS probes: bracket PreparedOntology::from_internal — before/after delta
    // directly answers whether the snapshot is a large allocation.
    crate::rss_probe::probe("before_prepared");
    // Second half of the prep-deadline fix: `from_internal` was the single
    // largest unbudgeted phase (26 of the 252 DNF ontologies never finished it
    // at all). `from_internal_with_deadline(.., None)` is the pre-change call.
    // #354: individual equalities the KB forces, added as `SameIndividual` so the
    // classify wedge sees them. The closure above is over the ontology without
    // them, so it is handed over only when none were added.
    let retry_candidate = wedge_cache
        .as_ref()
        .is_some_and(|c| c.retry_candidate.get().is_some());
    let derived = crate::derive_nominal_same(internal, wedge_cache, global_deadline);
    let (prep_internal, prep_closure) = if derived.pairs.is_empty() {
        (internal.clone(), Some(closure.clone()))
    } else {
        (crate::with_derived_same(internal, &derived.pairs), None)
    };
    let t_prepare = Instant::now();
    let Some(mut prepared) = PreparedOntology::from_internal_with_deadline(
        prep_internal,
        prep_deadline,
        // Hand over the closure computed above instead of re-saturating: the
        // same fixpoint over the same unmutated ontology. `sat_aborted` returns
        // early above, so this closure is complete.
        prep_closure,
    )?
    else {
        return Ok(classify_prep_timeout(
            internal,
            &reported,
            &index,
            &closure,
            "from_internal",
        ));
    };
    prepared.set_hard_deadline(global_deadline);
    // Only the unchanged clone uses the very same wedge input as the
    // precheck. Carry the need for a #661 recheck, never its outcome.
    if retry_candidate
        && derived.pairs.is_empty()
        && let Some(cache) = &prepared.consistency
    {
        let _ = cache.retry_candidate.set(());
    }
    crate::rss_probe::probe("after_prepared");

    // Sound ABox-driven inconsistency pre-check. If it fires, return
    // an every-class-unsatisfiable Classification (mirroring Konclude).
    // `abox_verdict()` is `get_or_init`-lazy, so the FIRST call is where the
    // check actually runs — it belongs inside the prepare line item, which is
    // why `t_prepare` is not stopped until after it.
    if let crate::abox_check::AboxVerdict::Inconsistent { reason } = prepared.abox_verdict() {
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!("abox_check: inconsistent — {reason:?}");
        }
        return Ok(classify_inconsistent(
            classes,
            index,
            analyze_fragment(internal),
        ));
    }

    let prepare_ms = elapsed_ms(t_prepare);

    // Per-class unsat probes — identical to the naive path. Reuse
    // the same parallel pattern.
    let mut stats = ClassificationStats {
        saturation_inverse_cut: closure.inverse_cut(),
        saturation_inverse_late: closure.inverse_late(),
        fragment: analyze_fragment(internal),
        saturate_wall_ms: saturate_ms,
        precheck_wall_ms: precheck_ms,
        prepare_wall_ms: prepare_ms,
        wedge_hierarchy_blind: wedge_hierarchy_blind(&prepared),
        wedge_clauses_refused: wedge_clauses_refused(&prepared),
        wedge_clauses_deferred: prepared.wedge_clauses_deferred(),
        derived_same: derived.pairs.len(),
        derived_same_undecided: derived.undecided,
        derived_same_candidates: derived.candidates,
        derived_same_probes: derived.probes,
        ..ClassificationStats::default()
    };

    // Phase 7: per-class label heuristic. Run wedge satisfiability per
    // named class ONCE; cache the root-node labels as a sound
    // non-subsumption pruner. Parallel via rayon — independent calls,
    // ~0.5-2 ms each (Horn case) + occasional slower disjunctive
    // cases. Consulted by find_direct_parents_top_down. See
    // docs/superpowers/specs/2026-06-02-per-class-label-heuristic-design.md.
    //
    // Disabled via `RUSTDL_LABEL_HEURISTIC=0`: every slot becomes
    // `NoVerdict`, so the walk falls through to the wedge/tableau
    // path uniformly (used by tests that exercise the wedge directly).
    let label_cache_start = Instant::now();
    // Empty unless `RUSTDL_DUMP_LABELS` is set; emptiness is the "off" test
    // inside the parallel map, so the non-diagnostic path pays one length check
    // per class against a ≥14.7 ms wedge call.
    let label_times: Vec<std::sync::atomic::AtomicU64> =
        if std::env::var_os("RUSTDL_DUMP_LABELS").is_some() {
            (0..n)
                .map(|_| std::sync::atomic::AtomicU64::new(0))
                .collect()
        } else {
            Vec::new()
        };
    // `RUSTDL_SKIP_PROVEN_SEARCHES` (default OFF): classes whose saturation row is proved
    // complete get it as their label oracle and skip the wedge search. See `proven_rows`.
    let proven = if crate::label_heuristic_enabled() && crate::skip_proven_searches_enabled() {
        let proven = crate::proven_rows::proven_rows(internal, &closure, global_deadline);
        if std::env::var_os("RUSTDL_TRACE").is_some() {
            eprintln!(
                "classify: proven rows: {}/{n} classes certified in {} ms ({} had a \
                 module inside the fragment, {} of them placed in a shared set{}){}",
                proven.certified,
                elapsed_ms(label_cache_start),
                proven.candidates,
                proven.shared,
                if proven.budget_spent {
                    ", walk budget spent"
                } else {
                    ""
                },
                proven
                    .refusal
                    .map(|why| format!(" (refused: {why})"))
                    .unwrap_or_default()
            );
        }
        stats.proven_rows = (0..n)
            .filter(|&i| proven.oracle(reported.class_id(i)).is_some())
            .map(|i| reported.iris()[i].clone())
            .collect();
        proven
    } else {
        crate::proven_rows::ProvenRows::default()
    };
    // `RUSTDL_SHARED_MODEL` (default ON): one checked model in place of the searches of the
    // classes that have an element in it. See `shared_model`.
    let certified_row = |i: usize| proven.oracle(reported.class_id(i));
    let shared = source
        .filter(|source| source.on() && crate::label_heuristic_enabled())
        .map(|source| {
            let undecided = |i: &usize| {
                !closure.is_unsatisfiable(reported.class_id(*i)) && certified_row(*i).is_none()
            };
            let searches = (0..n).filter(undecided).count();
            source.model(internal, &closure, searches, global_deadline)
        });
    // `RUSTDL_UNREAD_ROLES`: as above, now that there is a model.
    if let (Some(source), Some(shared)) = (source, shared)
        && !source.fill(shared, &closure)
    {
        return Err(ReasonError::NoVerdict);
    }
    // Its clash candidates are searched before the other classes.
    let clashing = shared.map_or(&[][..], |shared| &shared.clashing);
    let search_order = first_then_rest(clashing.iter().filter_map(|&c| reported.report_pos(c)), n);
    let mut label_cache: Vec<crate::LabelOracle> = if crate::label_heuristic_enabled() {
        // Phase 8: cache-build deadline is independent of per_pair_timeout.
        // The per-pair budget (typically 200 ms) is too tight for the ~5%
        // SROIQ classes that need a few hundred ms of wedge satisfiability;
        // cutting them off at NoVerdict bloats the tier walk's cache-miss
        // bucket. See `docs/phase8-recon.md`. Default 5000 ms; set
        // `RUSTDL_LABEL_CACHE_TIMEOUT_MS=0` for unbounded.
        //
        // Global-deadline cap: if a global wall-clock budget is active, each
        // per-class label deadline is capped at `global_deadline` via
        // `effective_deadline`. This ensures `classify_with_global_deadline`
        // actually returns near its promised deadline even when many label
        // classes stall (e.g. wine). The per-pair budget is still deliberately
        // NOT used here — the Phase-8 independence is preserved.
        // Adaptive build-once deadline (2026-06-25): scale to n × per_pair, clamped
        // [50 ms, 30 s]; env RUSTDL_LABEL_CACHE_TIMEOUT_MS overrides (0 = unbounded).
        // A fully unbounded run gets 0 (see below).
        // UNBOUNDED RUN (`RUSTDL_UNBOUNDED_LABEL_CACHE`, default ON): with no per-pair
        // timeout and no global deadline, a label build is not capped either (`0`). A
        // class that misses its cap loses its labels, and its pairs then go to the
        // per-pair search, which here is unbounded too; so the cap could only make the
        // run slower, and by how much depended on host load. See the flag's doc.
        let cache_ms = crate::label_cache_ms_for_run(
            n,
            per_pair_timeout,
            global_deadline.is_some(),
            crate::label_cache_env_override(),
            crate::unbounded_label_cache_enabled(),
        );
        // ESCALATION PROBE (`RUSTDL_LABEL_CACHE_PROBE`, default OFF).
        //
        // When bounded, `cache_ms` is `clamp(n × per_pair, 50, 30_000)`, so a SMALL-`n` ontology gets a
        // small budget regardless of what its builds actually need. Measured: with 49
        // classes and a 245 ms budget `ore_ont_5107` takes 6.68 s; at 1000 ms its builds
        // succeed and it takes **0.81 s** (8.2×). But raising the budget unconditionally
        // is decisively wrong — `ore_ont_9540` (50 classes) burns the whole budget on
        // every class and gains nothing, so it degrades monotonically: 8.91 s → 18.69 s
        // at 1000 ms → **120 s and 0 rows at 30 000 ms**. Over 19 such ontologies a
        // generous budget costs **112% aggregate wall** and takes one from `ok` to DNF.
        //
        // No single budget serves both (trade curve: `5107` needs >=1000 ms, `9540` is
        // harmed monotonically by any increase), so this probes a DISCRIMINATOR instead.
        // The discriminator is NOT "does a build succeed at the bigger budget" — that
        // question was tried and is refuted below. It is "does a bigger budget RESCUE a
        // build that FAILED at the small one". See the block below for the mechanism and
        // `docs/2026-08-19-label-cache-probe.md` for the three refuted alternatives.
        //
        // Bad-case cost is the strided scan plus ONE escalated build — bounded, and
        // independent of `n`, which is the objection that kills raising
        // `LABEL_CACHE_FLOOR_MS`.
        // Results the probe already computed, reused by the build loop below instead of
        // being recomputed. Empty unless the probe runs.
        let mut probe_reuse: Vec<(usize, crate::LabelOracle)> = Vec::new();
        let cache_ms = if crate::label_cache_probe_enabled()
            && crate::label_cache_env_override().is_none()
            && cache_ms != 0
            && cache_ms < crate::LABEL_CACHE_PROBE_MS
            && n > 1
        {
            // DIFFERENTIAL probe. "Does a build succeed at the bigger budget?" is the
            // WRONG question — measured, it escalates `ore_ont_9540` (its class 0
            // succeeds at BOTH budgets while 340 others fail at both) and costs it 2.1×.
            // The right question is whether a bigger budget rescues a build that FAILED
            // at the small one. Counters make the difference plain: at 250 ms vs 1000 ms
            // `9540` is `misses=340` → `misses=340` (identical — the budget converts
            // nothing), while `5107` is `misses=19` → `misses=0`.
            //
            // So: scan for a class that FAILS at the current budget, then retry that one
            // at the escalated budget. Escalate only if the retry succeeds. Bad-case cost
            // is the scan (budget the run would pay anyway) plus ONE escalated build.
            let small_dur = std::time::Duration::from_millis(cache_ms);
            let probe_dur = std::time::Duration::from_millis(crate::LABEL_CACHE_PROBE_MS);
            // STRIDED sample, not the first k. Measured: scanning classes 0..8 finds no
            // failing build on `ore_ont_5107` even though 19 of its 49 classes fail, so the
            // head-scan declined to escalate and lost the whole 8.2× win. Class indices are
            // not randomly ordered — the early ones are the cheap ones — so a head sample
            // is biased exactly against what it is looking for.
            let scan = n.min(crate::LABEL_CACHE_PROBE_SCAN);
            let stride = (n / scan).max(1);
            // REUSE what the scan builds, so the probe is not duplicated work — that
            // duplication is why the measured win was 3.46× instead of the 8.26× an
            // unconditional escalation achieves. **Sound because a VERDICT is a real
            // answer, independent of the budget that produced it**: raising the budget
            // cannot turn `Sat` into `Unsat`. A `NoVerdict` means only "did not finish",
            // so it is NOT carried over — the escalation arm re-runs that class.
            let mut failing: Option<usize> = None;
            for k in 0..scan {
                let i = (k * stride).min(n - 1);
                let id = reported.class_id(i);
                // #533: raw, so a demoted `Sat` is a finished build, not a failing one.
                // A settled demotion is reused as the final `NoVerdict` it is, which
                // also keeps the class from being built and counted again.
                let r = prepared
                    .classify_labels_raw(id, effective_deadline(global_deadline, Some(small_dur)));
                if matches!(r, crate::LabelOracle::NoVerdict) {
                    failing = Some(i);
                    break;
                }
                probe_reuse.push((i, prepared.settle_label_oracle(r)));
            }
            match failing {
                // Nothing fails at the current budget within the scan window, so there is
                // no evidence a larger one would buy anything. Keep the cheap budget.
                None => cache_ms,
                Some(i) => {
                    let id = reported.class_id(i);
                    // DECIDE with a budget strictly larger than the one we would APPLY.
                    // The decision was otherwise marginal: measured, the deciding class on
                    // `ore_ont_5107` failed its 1000 ms retry in one build and succeeded in
                    // another, from identical source — so escalation was a coin flip and the
                    // probe's benefit was not reproducible. A uniform 800 ms budget makes
                    // every class of that ontology succeed, so the class is far from needing
                    // 1000 ms; deciding at 2× removes the knife-edge without changing what
                    // gets applied on success.
                    let decide_dur = probe_dur.saturating_mul(2);
                    let rescued = prepared.classify_labels_raw(
                        id,
                        effective_deadline(global_deadline, Some(decide_dur)),
                    );
                    let rescued_nv = matches!(rescued, crate::LabelOracle::NoVerdict);
                    if !rescued_nv {
                        // Escalating, and this class is now decided — carry it over too.
                        probe_reuse.push((i, prepared.settle_label_oracle(rescued)));
                    }
                    if rescued_nv {
                        // Fails at BOTH budgets — the `9540` shape. Escalating would spend
                        // `n ×` the bigger budget and convert nothing.
                        cache_ms
                    } else {
                        crate::LABEL_CACHE_PROBE_MS
                    }
                }
            }
        } else {
            cache_ms
        };
        let per_class_cache_dur = if cache_ms == 0 {
            None
        } else {
            Some(std::time::Duration::from_millis(cache_ms))
        };
        // AGGREGATE phase bound (2026-08-08, opt-in `RUSTDL_LABEL_CACHE_TOTAL_MS`).
        // The per-class budget above bounds ONE class; it cannot bound a phase
        // that costs `n × per-class` with n up to 8,025. Folded into the same
        // `Option<Instant>` the global deadline already flows through, so the
        // skip-check and `effective_deadline` both see the tighter of the two and
        // the unset path is bit-identical to before. See `label_cache_total_ms`.
        let lc_deadline = match crate::label_cache_total_ms() {
            Some(ms) => {
                let pd = label_cache_start + std::time::Duration::from_millis(ms);
                Some(global_deadline.map_or(pd, |gd| gd.min(pd)))
            }
            None => global_deadline,
        };
        // Sparse index into the probe's results: `None` for the vast majority.
        let reuse: Vec<Option<crate::LabelOracle>> = if probe_reuse.is_empty() {
            Vec::new()
        } else {
            let mut v = vec![None; n];
            for (i, r) in probe_reuse {
                v[i] = Some(r);
            }
            v
        };
        let build = |i: usize| {
            if let Some(o) = certified_row(i) {
                return o.clone();
            }
            if let Some(o) = shared.and_then(|shared| shared.oracle(reported.class_id(i))) {
                return o;
            }
            // Already decided by the escalation probe, at a budget whose VERDICT is
            // valid here — skip the rebuild. See the probe block for why a verdict
            // carries over and a timed-out `NoVerdict` does not (a #533 demotion is
            // carried over: it is final).
            if let Some(Some(r)) = reuse.get(i) {
                return r.clone();
            }
            // Skip entirely once the global deadline has passed: there is no
            // point paying for a per-class wedge call that will instant-timeout
            // anyway. `NoVerdict` is sound — it makes the unsat-probe and
            // tier-walk fall through to the already-gd-bounded probe path.
            if lc_deadline.is_some_and(|gd| Instant::now() >= gd) {
                return crate::LabelOracle::NoVerdict;
            }
            let class_id = reported.class_id(i);
            // Effective deadline: earlier of the global deadline and the
            // per-class cache budget. When global_deadline is None, this
            // reproduces the pre-fix behaviour exactly.
            let deadline = effective_deadline(lc_deadline, per_class_cache_dur);
            // Per-class timing is recorded ONLY while dumping (diagnostic).
            // Counting classes where `labels == closure` is not the same
            // question as what fraction of the phase's WALL those classes
            // consume, and the cheap-to-certify classes may well be the
            // cheap-to-build ones — in which case certifying them buys far
            // less than their headcount suggests.
            if label_times.is_empty() {
                prepared.classify_labels(class_id, deadline)
            } else {
                let t = Instant::now();
                let o = prepared.classify_labels(class_id, deadline);
                label_times[i].store(
                    u64::try_from(t.elapsed().as_micros()).unwrap_or(u64::MAX),
                    std::sync::atomic::Ordering::Relaxed,
                );
                o
            }
        };
        let mut built = vec![crate::LabelOracle::NoVerdict; n];
        for part in &search_order {
            let oracles: Vec<crate::LabelOracle> = crate::par_map_collect(part, |&i| build(i));
            for (&i, o) in part.iter().zip(oracles) {
                built[i] = o;
            }
        }
        built
    } else {
        vec![crate::LabelOracle::NoVerdict; n]
    };
    stats.label_cache_build_wall_ms =
        u64::try_from(label_cache_start.elapsed().as_millis()).unwrap_or(u64::MAX);
    // Diagnostic-only: dump each class's pseudo-model root labels so the
    // "can k models replace n models?" coverage question can be answered
    // offline. Off unless `RUSTDL_DUMP_LABELS=<path>` is set; no effect on
    // any verdict. One line per class: `<class-idx> <verdict> <label-idx>*`.
    if let Some(path) = std::env::var_os("RUSTDL_DUMP_LABELS") {
        dump_label_cache(
            &label_cache,
            &closure,
            &label_times,
            &tainted_classes(internal, reported.num_class_ids()),
            &reported,
            n,
            std::path::Path::new(&path),
        );
    }
    // RSS probe: after label-cache build.
    crate::rss_probe::probe("after_label_cache");

    let t_unsat_probe = Instant::now();
    // #584 item 1: `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` verifies the trusted wedge
    // `Sat` verdicts on every fragment the wedge serves, i.e. everything but
    // `PureEl` (answered by the saturator, no wedge). It used to exempt `Horn` on the
    // premise "the Horn fixpoint carries Horn", which #124 refuted, and it never
    // covered this unsat probe's label `Sat`, so #564's miss
    // (`RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0`) survived the flag. Computed ONCE here from
    // the real `stats.fragment` (the per-worker stats in the tier walk are fresh
    // `default()`s) and used by the probe below and by `verify_prunes`.
    let verify_trusted_sat = crate::classify_verify_refutations_enabled()
        && !matches!(stats.fragment, FragmentClassification::PureEl);
    let cut_probes = std::sync::Mutex::new(Vec::new());
    // #192: with no wedge label for a class, keep the main tableau's model
    // labels as same-tier sweep candidates.
    let tableau_labels_on =
        crate::classify_tableau_labels_enabled() && crate::classify_same_tier_enabled();
    // #584 item 1: under `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` the unsat probe
    // verifies a wedge label `Sat` on the main tableau, and that model's labels must
    // replace the wedge label as the class's same-tier candidates: the same-tier pass
    // nominates only `sup ∈ labels(cand)`, so an unverified wedge label that lacks an
    // entailed same-tier (or later-tier) super never gets the pair asked, with nothing
    // counted (`p1.ofn` under `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0`).
    let is_invalid = |i: usize| matches!(label_cache.get(i), Some(crate::LabelOracle::Invalid(_)));
    // Classes whose wedge `Sat` counted no data values.
    let counts_data = |class_id: owl_dl_core::ClassId| {
        !prepared.data_counting_classes.is_empty()
            && (prepared.data_counting_classes.contains(&class_id)
                || closure
                    .subsumers_of(class_id)
                    .iter()
                    .any(|s| prepared.data_counting_classes.contains(s)))
    };
    // Classes whose wedge `Sat` the main tableau checks.
    let needs_verify = |class_id: owl_dl_core::ClassId| {
        let below_any = |set: &std::collections::HashSet<owl_dl_core::ClassId>| {
            !set.is_empty()
                && (set.contains(&class_id)
                    || (closure.subsumers_of(class_id).iter()).any(|s| set.contains(s)))
        };
        // Same defect as `counts_data` one construct over (issue #49): the wedge does no
        // NOMINAL counting either, so it reports `Sat` for a class whose `Min`/`Max` filler
        // is bounded to finitely many individuals: `C ≡ {a₁…a_N}` + `B ≡ ≥(N+1) r.C` ⟹
        // `B ⊑ ⊥` by pigeonhole. Measured: `classify` missed that while `rustdl sat B`
        // decided it. Gated OFF by default pending a wall measurement; sound either way,
        // since it only ever swaps a wedge `Sat` for the complete path.
        let counts_nominals = || {
            crate::nominal_counting_verify_enabled()
                && below_any(&prepared.nominal_counting_classes)
        };
        // THE SAME DEFECT ONE CONSTRUCT FURTHER (issue #91): `A ⊑ ≤1 r.(B ⊓ C)` with
        // `A ⊑ ≥2 r.(B ⊓ C)` makes `A` unsatisfiable (Konclude, HermiT, `rustdl sat A`),
        // but `classify` reported `unsatisfiable: []`. The clausifier named the complex `≤`
        // qualifier with only `Q ⊑ C`, so the wedge counted a name no node carried. Since
        // #554 (`RUSTDL_MAX_QUALIFIER_COVER`, default ON) a `≤` qualifier gets `C ⊑ Q` and
        // the wedge finds `A` itself; this probe stays as an independent second check.
        let complex_qualifier = || {
            crate::complex_qualifier_verify_enabled()
                && below_any(&prepared.complex_qualifier_counting_classes)
        };
        verify_trusted_sat || counts_data(class_id) || counts_nominals() || complex_qualifier()
    };
    let want_labels = |i: usize| {
        // #896: this model replaces the wedge's, or adds to it.
        if is_invalid(i) || counts_data(reported.class_id(i)) {
            return true;
        }
        tableau_labels_on
            && (verify_trusted_sat
                || !matches!(label_cache.get(i), Some(crate::LabelOracle::Sat { .. })))
    };
    let tableau_labels: std::sync::Mutex<Vec<(usize, Vec<owl_dl_core::ir::ClassId>)>> =
        std::sync::Mutex::new(Vec::new());
    let keep_labels = |i: usize, labels: Vec<owl_dl_core::ir::ClassId>| {
        if !labels.is_empty() {
            tableau_labels
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .push((i, labels));
        }
    };
    let probe_class = |i: usize| -> Result<(usize, bool, ProbeBy), ReasonError> {
        let class_id = reported.class_id(i);
        if closure.is_unsatisfiable(class_id) {
            return Ok((i, false, ProbeBy::Saturation));
        }
        // Perf (unsat-probe de-redundancy, 2026-06-10): the Phase-7 label
        // cache (the WEDGE) already decided satisfiability for most classes
        // during its build — reuse that verdict instead of re-running the
        // MAIN TABLEAU once per class (profiled as the dominant classify
        // wall: ~6 s alehif / ~22 s ore-10908; see the global-model spec's
        // TIER-WALK PROFILE). Soundness: `LabelOracle::Unsat` is a wedge
        // `Unsat` — sound for any ontology (the trusted direction) and
        // already trusted in `find_direct_parents_top_down`; `Sat` matches
        // the trust_sat model the label cache + pruning already rely on.
        // `NoVerdict`/absent (heuristic off, or build deadline) falls
        // through to the main-tableau probe unchanged. Third tuple field says
        // which engine decided (#568: a wedge `Sat` is counted apart, since it
        // is a trusted verdict that `trusted_sat_refutations` must see).
        if crate::unsat_via_labels_enabled() {
            match label_cache.get(i) {
                Some(crate::LabelOracle::Unsat { .. }) => {
                    return Ok((i, false, ProbeBy::WedgeUnsat));
                }
                Some(crate::LabelOracle::Sat { origin, .. }) => {
                    // Concrete-domain verify: the wedge has no `card_sat`
                    // and does not materialise DKey cardinality, so it
                    // reports a counting-clash class `Sat`. For a class
                    // carrying a `Min`/`Max`-over-DKey constraint (or a
                    // saturation-subclass of one), don't trust that `Sat`
                    // — fall through to the main tableau (which runs
                    // `concrete_domain_clash`). Sound: only swaps a wedge
                    // `Sat` for the complete path. Empty set ⇒ no overhead.
                    // #584: under `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS`, every label
                    // `Sat` is verified (a cut verification is recorded as a cut
                    // probe, so it reads `incomplete`, never a silent "sat").
                    let needs_verify =
                        *origin != crate::LabelOrigin::SharedModel && needs_verify(class_id);
                    if !needs_verify {
                        let by = match origin {
                            crate::LabelOrigin::ProvenRow => ProbeBy::ProvenRow,
                            crate::LabelOrigin::SharedModel => ProbeBy::SharedModel,
                            crate::LabelOrigin::Wedge | crate::LabelOrigin::MainTableau => {
                                ProbeBy::WedgeSat
                            }
                        };
                        return Ok((i, true, by));
                    }
                    // else: fall through to the main-tableau probe below.
                }
                // #896: an invalid graph is no model, so the class is as open as without
                // a verdict: probe it below.
                Some(crate::LabelOracle::Invalid(_) | crate::LabelOracle::NoVerdict) | None => {}
            }
        }
        let mut invalid = is_invalid(i);
        let started = invalid.then(Instant::now);
        let mut uncovered = match label_cache.get(i) {
            Some(crate::LabelOracle::Invalid(labels)) if labels.uncovered => Some(labels),
            _ => None,
        };
        let mut budget = unsat_probe_budget(per_pair_timeout);
        if invalid {
            if let Ok(b) = prepared.invalid_models.class_budget(
                class_id,
                budget,
                wedge_recheck_budget(),
                uncovered.is_some(),
            ) {
                budget = Some(b);
            } else {
                record_refused_probe(&cut_probes, i);
                prepared.invalid_models.note_refused();
                if let Some(labels) = uncovered.take() {
                    (labels.settled).store(true, std::sync::atomic::Ordering::Relaxed);
                    invalid = false;
                }
                if invalid {
                    return Ok((i, true, ProbeBy::Tableau));
                }
                if !needs_verify(class_id) {
                    return Ok((i, true, ProbeBy::WedgeSat));
                }
            }
        }
        let _charge = uncovered.map(|_| prepared.invalid_models.gap_retry());
        let _command = started.and_then(|_| prepared.invalid_models.charge_command());
        // Use effective_deadline so that a global wall-clock budget
        // bounds the unsat probe just as it bounds pair probes. The per-class
        // budget is additionally capped by `RUSTDL_UNSAT_PROBE_MS` (inert when
        // unset) so this phase cannot starve `tier_walk` — see
        // `unsat_probe_budget`.
        if let Some(deadline) = effective_deadline(global_deadline, budget) {
            // Robustness: a `NoVerdict` (tableau internal cap, hit
            // on large workloads like SIO) is treated as "possibly
            // satisfiable" — the class survives the unsat probe,
            // sound under-approximation. Crashing classify on a
            // single oversized class is worse.
            let mut labels = Vec::new();
            let probe = if want_labels(i) {
                prepared.decide_classify_labelled(
                    Some(deadline),
                    move |pool| pool.atomic(class_id),
                    &mut labels,
                )
            } else {
                prepared.decide_classify_with_deadline(deadline, move |pool| pool.atomic(class_id))
            };
            keep_labels(i, labels);
            let sat = match probe {
                Ok(Some(s)) => s,
                Ok(None) | Err(crate::ReasonError::NoVerdict) => {
                    // Possibly unsat: recorded so the result is flagged
                    // incomplete (#218). A budgeted `NoVerdict` is the routine
                    // depth-cap cut (#288), not a #462 no-verdict, unless the
                    // probe's saturation stalled (#475; `last_probe_stalled` is
                    // false on every other outcome, `Ok(None)` included).
                    record_cut_probe(&cut_probes, i, crate::last_probe_stalled(), invalid);
                    if let Some(started) = started {
                        prepared.invalid_models.note_cut(class_id, started);
                    }
                    true
                }
                Err(other) => return Err(other),
            };
            Ok((i, sat, ProbeBy::Tableau))
        } else {
            // No deadline, but a `RUSTDL_MAX_NODES` trip still yields no
            // verdict; record it like a deadline cut (#218).
            let mut labels = Vec::new();
            let probe = if want_labels(i) {
                prepared.decide_classify_labelled(
                    None,
                    move |pool| pool.atomic(class_id),
                    &mut labels,
                )
            } else {
                prepared.decide_classify_raw(move |pool| pool.atomic(class_id))
            };
            keep_labels(i, labels);
            // #462: a deadline-free `NoVerdict` is a cut too, counted apart; it
            // used to abort classify.
            let (verdict, no_verdict) = match probe {
                Err(crate::ReasonError::NoVerdict) => (None, true),
                r => (r?, false),
            };
            if verdict.is_none() {
                record_cut_probe(&cut_probes, i, no_verdict, invalid);
                if let Some(started) = started {
                    prepared.invalid_models.note_cut(class_id, started);
                }
            }
            Ok((i, verdict.unwrap_or(true), ProbeBy::Tableau))
        }
    };
    let mut unsat_probe_results: Vec<(usize, bool, ProbeBy)> = Vec::with_capacity(n);
    for part in &search_order {
        let results: Result<Vec<_>, ReasonError> =
            crate::par_map_collect(part, |&i| probe_class(i));
        unsat_probe_results.extend(results?);
    }
    flag_cut_probes(cut_probes, &mut stats);
    // #896: a class refused its probe goes on with the wedge's labels, as without the flag.
    // As a `Sat` it also has the cheap ways to skip all other classes at once.
    for oracle in &mut label_cache {
        if let crate::LabelOracle::Invalid(old) = &*oracle
            && old.settled.load(std::sync::atomic::Ordering::Relaxed)
        {
            *oracle = prepared.settle_label_oracle(crate::LabelOracle::Sat {
                labels: old.labels.clone(),
                derived_sups: old.derived_sups.clone(),
                abox_blind: old.abox_blind,
                block_flagged: old.block_flagged,
                origin: crate::LabelOrigin::Wedge,
            });
        }
    }
    let mut unsatisfiable_idxs: HashSet<usize> = HashSet::new();
    for (i, is_sat, by) in unsat_probe_results {
        match by {
            ProbeBy::Saturation => stats.saturation_unsat_hits += 1,
            ProbeBy::WedgeUnsat => stats.wedge_unsat_probe_hits += 1,
            ProbeBy::WedgeSat => {
                stats.wedge_sat_probe_hits += 1;
                if let Some(crate::LabelOracle::Sat {
                    block_flagged: true,
                    ..
                }) = label_cache.get(i)
                {
                    stats
                        .wedge_block_flagged_sat_classes
                        .push(reported.iris()[i].clone());
                }
            }
            ProbeBy::ProvenRow => stats.proven_row_sat_hits += 1,
            ProbeBy::SharedModel => stats.shared_model_sat_hits += 1,
            ProbeBy::Tableau => stats.tableau_unsat_calls += 1,
        }
        if !is_sat {
            unsatisfiable_idxs.insert(i);
        }
    }
    // #896: the main tableau's own model of a class takes the place of the wedge's invalid
    // one. A class absent from its root is false there (every absorbed rule fires on a
    // positive label), so it prunes as a wedge model does, for one probe per class. Not
    // where the main tableau's `Sat` need not be a model: such a class tests its pairs.
    if label_cache
        .iter()
        .any(|o| matches!(o, crate::LabelOracle::Invalid(_)))
        && prepared.main_tableau_sat_is_model()
    {
        for (i, labels) in tableau_labels
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
        {
            if let crate::LabelOracle::Invalid(old) = &label_cache[*i] {
                label_cache[*i] = crate::LabelOracle::Sat {
                    labels: labels.iter().copied().collect(),
                    derived_sups: old.derived_sups.clone(),
                    abox_blind: false,
                    block_flagged: false,
                    origin: crate::LabelOrigin::MainTableau,
                };
            }
        }
    }
    // Where the wedge counted no data values, its labels can lack an entailed class, and
    // pruning by them never asks that pair (`counting_relevant`, which would answer it, is
    // read only for the pairs asked). The main tableau's labels only add candidates.
    for (i, labels) in tableau_labels
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
    {
        if counts_data(reported.class_id(*i))
            && let Some(crate::LabelOracle::Sat { labels: known, .. }) = label_cache.get_mut(*i)
        {
            known.extend(labels.iter().copied());
        }
    }
    stats.unsat_probe_wall_ms = elapsed_ms(t_unsat_probe);

    // EARLY INCONSISTENCY EXIT (#128). The same `probe_says_inconsistent` also
    // runs after the tier walk, but by then the walk and the defined sweeps have
    // been computed — and if the probe fires they are thrown away wholesale, since
    // an inconsistent KB makes every class unsatisfiable and
    // `classify_inconsistent` rebuilds the result from scratch.
    //
    // Its layer-1 evidence is ready HERE: an asserted instance of an unsatisfiable
    // class is sound and exact, and `unsatisfiable_idxs` is final from this point
    // (the walk below only reads it). So when the KB is provably inconsistent we
    // can say so before paying for a hierarchy nobody will look at.
    //
    // Measured on `ore_ont_16372` (inconsistent per Konclude AND HermiT, and the
    // ontology whose wall regression gates `RUSTDL_CLASSIFY_ROLE_HIERARCHY`):
    // 31.6 s -> 5.8 s with byte-identical output, because tier_walk (20.5 s) and
    // sweeps (5.5 s) are skipped rather than computed-then-discarded.
    //
    // ADMISSION. The late probe's normal admission — "some class is already proved
    // unsatisfiable" — is NOT yet satisfied here on the ontology this targets:
    // `ore_ont_16372`'s 744 unsat classes are discovered BY the walk, so
    // `unsatisfiable_idxs` is still empty at this point and a straight hoist fires
    // nothing (measured: no change). The evidence available early is the label
    // cache's `NoVerdict` count — per-class wedge satisfiability that did not
    // converge inside its budget. That is the same "we did not look long enough"
    // species the existing `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE` arm already admits
    // on, which is why it is the right signal rather than a new idea.
    //
    // A wrong admission costs a bounded probe, never a wrong answer: the probe
    // PROVES inconsistency (layer 1 is an asserted instance of an unsatisfiable
    // class; the rest are bounded wedge/⊤ probes under their own budget). It can
    // only turn "no verdict yet" into a proof-backed all-unsat.
    //
    // It CAN change output: on a KB where the late probe would never have been
    // admitted but the early one is, and the probe succeeds, the result becomes
    // all-unsat where it previously was a partial hierarchy. That is a row GAIN
    // backed by a proof (FP=0), not a loss — but it is a behaviour change, so it is
    // gated and must clear the corpus net and the two-arm ORE sweep before the
    // default moves.
    let noverdict = label_cache
        .iter()
        .filter(|o| matches!(o, crate::LabelOracle::NoVerdict))
        .count();
    let early_admitted = crate::early_inconsistency_probe_enabled() && n > 0 && noverdict * 4 >= n;
    if early_admitted
        && probe_says_inconsistent(
            internal,
            &prepared,
            &reported,
            &unsatisfiable_idxs,
            n,
            &mut stats,
            true,
            probe_budget(),
        )
    {
        return Ok(classify_inconsistent(classes, index, stats.fragment));
    }

    // Compute closure-subsumer counts once per class (used for sort key and
    // tier grouping). `subsumers_count` is O(1) (no Vec allocation) vs
    // `subsumers_of` (allocates Vec<ClassId> per call). sort_by_key calls the
    // key fn O(n log n) times; pre-computing avoids repeated allocations.
    let subsumer_counts: Vec<usize> = (0..n)
        .map(|i| {
            let id = reported.class_id(i);
            closure.subsumers_count(id)
        })
        .collect();

    // Sort the satisfiable classes by ascending closure-subsumer
    // count — "most general first". This ordering means when we
    // place class `c`, every class that could be `c`'s parent has
    // already been placed (modulo same-tier siblings, which are
    // handled by the walk's iterative refinement).
    let mut order: Vec<usize> = (0..n).filter(|i| !unsatisfiable_idxs.contains(i)).collect();
    order.sort_by_key(|&i| subsumer_counts[i]);

    // `direct_supers[i]` = direct super-classes of `i` placed so
    // far. The hierarchy is built tier-by-tier: a tier is the set
    // of classes that share a closure-subsumer count. Within a
    // tier, classes are independent of each other w.r.t. the
    // hierarchy walk (none has been placed yet; they don't appear
    // in any frontier), so the tier processes in parallel via
    // rayon. Cross-tier subsumption that the walk can't see is
    // recovered by the closure-seed step in the entailment-matrix
    // builder below.
    let mut direct_supers: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut direct_children: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut top_level: Vec<usize> = Vec::new();
    // `top_pos[i]` = position of `i` in `top_level`, or `NOT_TOP_LEVEL`.
    let mut top_pos: Vec<u32> = vec![NOT_TOP_LEVEL; n];

    // Group `order` into tiers of equal closure-subsumer count.
    // Reuse the pre-computed `subsumer_counts` — no additional subsumers_of calls.
    let mut tiers: Vec<Vec<usize>> = Vec::new();
    {
        let mut current: Vec<usize> = Vec::new();
        let mut current_rank: Option<usize> = None;
        for &c in &order {
            let rank = subsumer_counts[c];
            if current_rank.is_some_and(|r| r != rank) {
                tiers.push(std::mem::take(&mut current));
            }
            current_rank = Some(rank);
            current.push(c);
        }
        if !current.is_empty() {
            tiers.push(current);
        }
    }

    // Phase 2: classes whose subsumption pairs must be counting-verified —
    // a data-counting class, or one with a counting subsumer. Empty (the
    // whole corpus) ⇒ the guard in `subsumes_via_tableau` never fires.
    let counting_relevant: std::collections::HashSet<owl_dl_core::ClassId> =
        if !crate::counting_pair_verify_enabled() || prepared.data_counting_classes.is_empty() {
            std::collections::HashSet::new()
        } else {
            (0..n)
                .map(|i| reported.class_id(i))
                .filter(|&c| {
                    prepared.data_counting_classes.contains(&c)
                        || closure
                            // `subsumers_of` is the EL closure (under-approximate): a
                            // missing subsumer only SKIPS a counting pair (sound MISS),
                            // never causes a false subsumption.
                            .subsumers_of(c)
                            .iter()
                            .any(|s| prepared.data_counting_classes.contains(s))
                })
                .collect()
        };

    // RSS probe: pair counter for the tier walk.  Incremented in the serial
    // merge loop (post-rayon collect) to avoid interleaved output from rayon
    // worker threads.  We chose the serial-merge site rather than the rayon
    // closure because: (a) output ordering is deterministic, (b) we want a
    // coarse sawtooth that reflects allocated-then-freed per unit of work, and
    // (c) the atomic overhead per class in rayon workers would be visible noise.
    let mut rss_pair_counter: u64 = 0;
    // THE fix for the mis-attribution: `tier_walk_wall_ms` is now this interval,
    // not `total − (label_cache + snapshot_build + snapshot_replay)`.
    // #160: verify label-heuristic prunes rather than trusting them wherever the
    // prune rests on a trusted wedge `Sat`: every fragment but `PureEl` (#584 item 1;
    // it used to exempt `Horn`). `verify_trusted_sat` is computed from the real
    // `stats.fragment`; the per-worker `local_stats` below is a fresh `default()`
    // whose fragment is `OutOfFragment` regardless of the ontology. Verification is
    // budgeted (`PruneVerifyGauge`): a prune the gauge stops paying for stays
    // trusted and is counted in `trusted_sat_refutations`.
    let verify_prunes = verify_trusted_sat;
    let t_tier_walk = Instant::now();
    for tier in &tiers {
        // Each tier member walks the snapshot of `direct_children`
        // + `top_level` as of tier entry and returns its
        // `direct_parents` + a stats delta. Parallel since none of
        // them read or write each other's slot.
        let tier_results: Result<Vec<(usize, Vec<usize>, ClassificationStats)>, ReasonError> =
            crate::par_map_collect(tier, |&c| {
                let mut local_stats = ClassificationStats::default();
                let parents = find_direct_parents_top_down(
                    c,
                    &reported,
                    &closure,
                    &prepared,
                    &direct_supers,
                    &direct_children,
                    &top_level,
                    &top_pos,
                    per_pair_timeout,
                    global_deadline,
                    &label_cache,
                    &counting_relevant,
                    verify_prunes,
                    &mut local_stats,
                )?;
                Ok((c, parents, local_stats))
            });
        let tier_results = tier_results?;
        // Serial merge of the tier's results into the global state.
        for (c, parents, sd) in tier_results {
            stats.saturation_subsumption_hits += sd.saturation_subsumption_hits;
            stats.tableau_subsumption_calls += sd.tableau_subsumption_calls;
            stats.diverged_tail_skips += sd.diverged_tail_skips;
            stats.stall_tail_skips += sd.stall_tail_skips;
            stats.fallthrough_ran += sd.fallthrough_ran;
            stats.fallthrough_subsumed += sd.fallthrough_subsumed;
            stats.fallthrough_notsubsumed += sd.fallthrough_notsubsumed;
            stats.fallthrough_noverdict += sd.fallthrough_noverdict;
            stats.fallthrough_from_diverged += sd.fallthrough_from_diverged;
            stats.fallthrough_subsumed_diverged += sd.fallthrough_subsumed_diverged;
            stats.wedge_refire_cut |= sd.wedge_refire_cut;
            stats.timed_out_pairs += sd.timed_out_pairs;
            stats.recovered_wedge_timeouts += sd.recovered_wedge_timeouts;
            stats.depth_capped_pairs += sd.depth_capped_pairs;
            stats.no_verdict_pairs += sd.no_verdict_pairs;
            stats
                .timed_out_pair_ids
                .extend(sd.timed_out_pair_ids.iter().copied());
            stats.hyper_proven_pairs += sd.hyper_proven_pairs;
            stats.hyper_refuted_pairs += sd.hyper_refuted_pairs;
            stats.hyper_refuted_fast_pairs += sd.hyper_refuted_fast_pairs;
            stats.hyper_refuted_fast_flipped_pairs += sd.hyper_refuted_fast_flipped_pairs;
            stats.counting_verified_pairs += sd.counting_verified_pairs;
            stats.label_cache_pruned += sd.label_cache_pruned;
            stats.proven_row_pruned += sd.proven_row_pruned;
            stats.tableau_model_pruned += sd.tableau_model_pruned;
            stats.shared_model_pruned += sd.shared_model_pruned;
            stats.label_cache_prunes_verified += sd.label_cache_prunes_verified;
            stats.label_cache_pass_through += sd.label_cache_pass_through;
            stats.label_cache_misses += sd.label_cache_misses;
            stats.snapshot_replay_used += sd.snapshot_replay_used;
            stats.snapshot_replay_subsumed += sd.snapshot_replay_subsumed;
            stats.snapshot_replay_not_subsumed += sd.snapshot_replay_not_subsumed;
            stats.snapshot_replay_aborts += sd.snapshot_replay_aborts;
            stats.snapshot_cache_falls_through += sd.snapshot_cache_falls_through;
            for (k, v) in sd.pairs_per_sub {
                *stats.pairs_per_sub.entry(k).or_insert(0) += v;
            }
            for (i, cnt) in sd.wedge_cost_histogram_ms.iter().enumerate() {
                stats.wedge_cost_histogram_ms[i] += cnt;
            }
            for &p in &parents {
                direct_children[p].push(c);
            }
            if parents.is_empty() {
                top_pos[c] = u32::try_from(top_level.len()).expect("class index fits in u32");
                top_level.push(c);
            }
            direct_supers[c] = parents;
            // RSS pair probe: emit every RUSTDL_TRACE_RSS_EVERY classes (default
            // 100).  Placed at the end of the serial-merge body so the counter
            // tracks completed classes, not started ones.
            rss_pair_counter += 1;
            crate::rss_probe::probe_pair(rss_pair_counter);
        }
    }
    stats.tier_walk_wall_ms = elapsed_ms(t_tier_walk);

    // Defined-sup sweep: same-tier inferred subsumptions are missed by
    // the parallel walk above ("two same-tier classes don't see each
    // other"). Empirically on pizza, **every** such missed sup is a
    // class with an `EquivalentClasses(Name, ComplexExpr)` axiom
    // (definitions like `VegetarianTopping ≡ Topping ⊓ ¬(Meat ⊔ Fish)`
    // or `SpicyPizza ≡ Pizza ⊓ ∃hT.SpicyTopping`), and the gap closes
    // when we test each candidate sub against those defined sups
    // directly. A naive within-tier `n²` is intractable
    // (> 24 min on pizza); restricting the sup side to defined classes
    // cuts the cost to `defined_count × all_classes` (~1.5 k pairs on
    // pizza), tightening the per-pair budget to 200 ms (most wedge
    // calls finish in < 100 ms; the slow tail times out as "not
    // subsumed" — sound under-approximation), parallel via rayon.
    let t_sweeps = Instant::now();
    let defined_sups: Vec<usize> = {
        let mut set: std::collections::HashSet<usize> = std::collections::HashSet::new();
        for ax in &internal.axioms {
            if let owl_dl_core::ontology::Axiom::EquivalentClasses(ids) = ax {
                let has_complex = ids.iter().any(|c| {
                    !matches!(
                        internal.concepts.get(*c),
                        owl_dl_core::ir::ConceptExpr::Atomic(_)
                    )
                });
                if has_complex {
                    for c in ids {
                        if let owl_dl_core::ir::ConceptExpr::Atomic(cls) = internal.concepts.get(*c)
                        {
                            // `report_pos` is `None` for a DKey filler — a DKey
                            // is never a reportable sup, so skipping is correct.
                            if let Some(i) = reported.report_pos(*cls)
                                && !unsatisfiable_idxs.contains(&i)
                            {
                                set.insert(i);
                            }
                        }
                    }
                }
            }
        }
        set.into_iter().collect()
    };
    // SP1.1 Layer B moved (2026-09-22): it used to UNION every label-set member
    // into this sweep's sup side, which made the loop below enumerate
    // O(|sups| × n) candidate pairs (62M pruned pairs on `ore_ont_9577`) and —
    // worse — gave every NoVerdict-oracle candidate a budget-burning tableau
    // probe against EVERY label-derived sup: a 610-ontology paired sweep found
    // 27 ontologies going complete → DNF from exactly that. Every measured
    // recovery (`ore_ont_16457` +695, `9577`, `15066`, `chaincompose`) is a
    // label PASS-THROUGH pair (`misses=0` on all), so Layer B is now the
    // INVERTED, label-driven pass after this loop: it generates only the pairs
    // whose sup is in `labels(cand)` — the pairs this sweep would have
    // pass-through-probed — and never enumerates the rest.
    let sweep_sups: Vec<usize> = defined_sups.clone();
    // Sweep budget (`pair_budgets`, above): honour the caller's per_pair_timeout so that
    // pairs requiring more than the default 200 ms (e.g. ones that
    // need the hyper wedge but converge in 1–5 s) aren't silently
    // dropped to "not subsumed". Before this fix, the sweep
    // hardcoded 200 ms regardless of the caller's request, which
    // caused MISSED entailments on GALEN's PathologicalCondition
    // pattern and SIO/notgalen residuals that the wedge proves
    // sub-second via direct probe but exceed 200 ms under the
    // top-down classifier's tier-parallel load.
    // Opt-in defined-sup VERIFY mode (RUSTDL_CLASSIFY_DEFINED_SWEEP): for a class
    // defined via a non-EL body, the wedge's label countermodel is an unreliable
    // counterexample, so the label prune drops true `cand ⊑ D`. When on, bypass the
    // label gate for these sups and verify via full tableau (trust_sat=false).
    // Sound (FP=0): only tableau-confirmed edges added. See classify_defined_sweep_enabled.
    let defined_verify_mode = crate::classify_defined_sweep_enabled();
    let defined_set: std::collections::HashSet<usize> = defined_sups.iter().copied().collect();
    // Without verification a class whose trusted label set lacks the sup is pruned
    // untested, so list the others from an index instead of testing every class.
    let sweep_index = (!defined_verify_mode && !verify_prunes).then(|| {
        SweepIndex::build(
            &sweep_sups,
            &reported,
            &closure,
            &label_cache,
            &unsatisfiable_idxs,
        )
    });
    // `known[i] == stamp`: `i` is `sup` or already known below it.
    let mut known: Vec<u32> = vec![0; n];
    let mut stamp: u32 = 0;
    for &sup in &sweep_sups {
        // Global-deadline bail (BEFORE the O(n) candidate enumeration below):
        // once the aggregate deadline passes, abandon the rest of the sweep.
        // The old code `continue`d through every remaining sup — enumerating
        // O(n) candidates each (O(n²) total) and materializing up to O(n²)
        // undecided-pair ids into `timed_out_pair_ids` — a multi-minute /
        // multi-GB pathology on large out-of-EL ontologies (DL-approximated
        // SNOMED `ore_ont_3215`: 3.3B pairs / ~26 GB / +227 s past a 90 s
        // budget). Bail instead, recording the unswept sups so the hierarchy is
        // flagged INCOMPLETE (`completeness_guaranteed()` false; the CLI warning
        // fires). `undecided_pairs()` is then a lower bound, not an exhaustive
        // enumeration. Sound: the sweep only ADDS oracle-confirmed edges, so
        // abandoning it only omits subsumptions — a MISS at worst, never an FP.
        if global_deadline.is_some_and(|gd| Instant::now() >= gd) {
            // One marker (invariant-safe: +1 count, +1 id) then bail — do NOT
            // enumerate O(n) candidates per remaining sup.
            let s = u32::try_from(sup).expect("class index fits in u32");
            stats.timed_out_pairs += 1;
            stats.timed_out_pair_ids.push((s, s));
            break;
        }
        let sup_verify = defined_verify_mode && defined_set.contains(&sup);
        let sup_id = reported.class_id(sup);
        // Parallel test of candidate subs. Skip pairs already known via
        // closure or the existing direct-supers transitive closure: walk down
        // from `sup` to mark the latter.
        stamp += 1;
        known[sup] = stamp;
        let mut frontier = direct_children[sup].clone();
        while let Some(c) = frontier.pop() {
            if known[c] != stamp {
                known[c] = stamp;
                frontier.extend(direct_children[c].iter().copied());
            }
        }
        let candidates: Vec<usize> = if let Some(index) = &sweep_index {
            let (candidates, pruned) = index.candidates(sup, &mut known, stamp);
            stats.label_cache_pruned += pruned.wedge;
            stats.proven_row_pruned += pruned.proven;
            stats.tableau_model_pruned += pruned.tableau;
            stats.shared_model_pruned += pruned.shared;
            candidates
        } else {
            (0..n)
                .filter(|&cand| known[cand] != stamp && !unsatisfiable_idxs.contains(&cand))
                .filter(|&cand| !closure.contains(reported.class_id(cand), sup_id))
                .collect()
        };
        let probe_results: Vec<(usize, bool, ClassificationStats)> =
            crate::par_map_collect(&candidates, |&cand| {
                let cand_id = reported.class_id(cand);
                let mut local_stats = ClassificationStats::default();
                // Phase 7 label-heuristic gate — same logic as the tier
                // walk's `find_direct_parents_top_down` inner loop.
                // Gate on `labels(cand)` membership of `sup_id`:
                //   Sat(labels) + sup_id ∉ labels → prune (sound
                //     counterexample model; same oracle the wedge built).
                //   Sat(labels) + sup_id ∈ labels → fall through to
                //     subsumes_via_tableau (may be coincidence of model).
                //   Unsat → vacuously subsumed (cand filtered by
                //     unsatisfiable_idxs above, so this branch is
                //     near-dead, but mirror for faithfulness).
                //   NoVerdict | None → fall through (oracle incomplete;
                //     wine's oracle is mostly NoVerdict, so wine's
                //     verdicts are unchanged). RUSTDL_LABEL_HEURISTIC=0
                //     makes the cache all-NoVerdict → full fall-through
                //     (free opt-out, no new flag needed).
                let subsumed = if sup_verify {
                    // VERIFY mode (opt-in): the label countermodel is unreliable for
                    // this non-EL-defined sup, so skip the label prune and verify with
                    // the full tableau (trust_sat=false). Sound — only a tableau `unsat`
                    // yields `true`; a spurious wedge `Sat` times out / returns false
                    // (a MISS, never an FP).
                    local_stats.label_cache_misses += 1;
                    subsumes_via_tableau(
                        &prepared,
                        &reported,
                        cand_id,
                        sup_id,
                        sweep_budget,
                        global_deadline,
                        false,
                        &counting_relevant,
                        &mut local_stats,
                    )
                    .ok()
                    .flatten()
                    .unwrap_or(false)
                } else {
                    match label_cache.get(cand) {
                        Some(crate::LabelOracle::Sat { labels, origin, .. }) => {
                            if labels.contains(&sup_id) {
                                // sup_id ∈ labels: might be coincidence of
                                // model; verify via subsumes_via_tableau.
                                local_stats.label_cache_pass_through += 1;
                                subsumes_via_tableau(
                                    &prepared,
                                    &reported,
                                    cand_id,
                                    sup_id,
                                    sweep_budget,
                                    global_deadline,
                                    true,
                                    &counting_relevant,
                                    &mut local_stats,
                                )
                                .ok()
                                .flatten()
                                .unwrap_or(false)
                            } else if verify_prunes
                                && !origin.is_proved()
                                && prepared.prune_gauge.pay()
                            {
                                // #160 — see the tier-walk site (adaptive since
                                // 2026-09-26, same gauge).
                                local_stats.label_cache_prunes_verified += 1;
                                {
                                    use std::sync::atomic::Ordering::Relaxed;
                                    prepared.prune_gauge.verified.fetch_add(1, Relaxed);
                                }
                                let t_verify = Instant::now();
                                let subsumed = subsumes_via_tableau(
                                    &prepared,
                                    &reported,
                                    cand_id,
                                    sup_id,
                                    sweep_budget,
                                    global_deadline,
                                    false,
                                    &counting_relevant,
                                    &mut local_stats,
                                )
                                .ok()
                                .flatten()
                                .unwrap_or(false);
                                {
                                    use std::sync::atomic::Ordering::Relaxed;
                                    let us = u64::try_from(t_verify.elapsed().as_micros())
                                        .unwrap_or(u64::MAX);
                                    prepared.prune_gauge.spent_us.fetch_add(us, Relaxed);
                                    if subsumed {
                                        prepared.prune_gauge.flipped.fetch_add(1, Relaxed);
                                    }
                                }
                                subsumed
                            } else {
                                // sup_id ∉ labels: sound non-subsumption
                                // WHEN THE COMPLETION IS COMPLETE (in fragment).
                                *local_stats.prunes_of(*origin) += 1;
                                false
                            }
                        }
                        Some(crate::LabelOracle::Unsat { .. }) => {
                            // cand is unsatisfiable: vacuously subsumed.
                            true
                        }
                        Some(crate::LabelOracle::Invalid(inv)) => {
                            local_stats.label_cache_misses += 1;
                            invalid_class_pair(
                                inv,
                                &prepared,
                                &reported,
                                (cand_id, sup_id),
                                sweep_budget,
                                (global_deadline, per_pair_timeout),
                                &counting_relevant,
                                &mut local_stats,
                            )
                            .unwrap_or(false)
                        }
                        Some(crate::LabelOracle::NoVerdict) | None => {
                            // Oracle incomplete — fall through to per-pair.
                            local_stats.label_cache_misses += 1;
                            subsumes_via_tableau(
                                &prepared,
                                &reported,
                                cand_id,
                                sup_id,
                                sweep_budget,
                                global_deadline,
                                true,
                                &counting_relevant,
                                &mut local_stats,
                            )
                            .ok()
                            .flatten()
                            .unwrap_or(false)
                        }
                    }
                };
                (cand, subsumed, local_stats)
            });
        for (cand, subsumed, sd) in probe_results {
            fold_probe_stats(&mut stats, sd);
            if subsumed && !direct_supers[cand].contains(&sup) {
                direct_supers[cand].push(sup);
                direct_children[sup].push(cand);
            }
        }
    }

    // SP1.1 Layer B (RUSTDL_CLASSIFY_SAME_TIER=1): label-driven same-tier pass.
    // The tier walk never compares same-tier classes (#160 Gap 1), and the
    // hierarchy-aware label oracle (Layer A) is where the engine's evidence for
    // such a pair lives: `sup ∈ labels(cand)`. This pass enumerates exactly
    // those pairs — the ones the old sup-union sweep would have pass-through
    // probed — and verifies each via the tableau (`trust_sat=true`), so every
    // recorded edge is oracle-confirmed: sound, FP-safe by the same argument as
    // the sweep above.
    //
    // What it deliberately does NOT do, and why that is the design: the old
    // shape also probed every NoVerdict-oracle candidate against every
    // label-derived sup. Those pairs have no positive evidence, hit ~0% (every
    // measured recovery is a pass-through pair), and burn a full per-pair
    // budget each — the mechanism that took 27 of 610 ORE ontologies from
    // complete to DNF. Dropping them is a MISS at worst, and one the default
    // path misses anyway.
    if crate::classify_same_tier_enabled() {
        // Pair generation: sups from labels, minus self/unsat/defined (pass 1
        // above already probed defined sups), minus closure-known.
        let mut by_sup: std::collections::HashMap<usize, Vec<usize>> =
            std::collections::HashMap::new();
        let mut add_candidates =
            |cand: usize, labels: &mut dyn Iterator<Item = owl_dl_core::ir::ClassId>| {
                let cand_id = reported.class_id(cand);
                for sup_id in labels {
                    if let Some(sup) = reported.report_pos(sup_id)
                        && sup != cand
                        && !unsatisfiable_idxs.contains(&sup)
                        && !defined_set.contains(&sup)
                        && !closure.contains(cand_id, sup_id)
                    {
                        by_sup.entry(sup).or_default().push(cand);
                    }
                }
            };
        // #192: classes with no wedge label contribute the main tableau's model
        // labels instead (collected by the per-class unsat probe). #584: under
        // `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` a class whose wedge `Sat` was verified
        // has both; its tableau labels supersede the unverified wedge label.
        let mut tableau_labels = tableau_labels
            .into_inner()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // Not for a class that counts data values: its entry in `label_cache` holds both
        // sets by now, and a superclass that only the wedge saw must be asked too.
        tableau_labels.retain(|(cand, _)| {
            !counts_data(reported.class_id(*cand))
                || !matches!(label_cache.get(*cand), Some(crate::LabelOracle::Sat { .. }))
        });
        let has_tableau_labels: std::collections::HashSet<usize> =
            tableau_labels.iter().map(|(cand, _)| *cand).collect();
        for cand in 0..n {
            if unsatisfiable_idxs.contains(&cand) || has_tableau_labels.contains(&cand) {
                continue;
            }
            match label_cache.get(cand) {
                Some(crate::LabelOracle::Sat { labels, .. }) => {
                    add_candidates(cand, &mut labels.iter().copied());
                }
                // #896: not a model, but still where an entailed super most likely shows.
                // The class is already recorded as cut.
                Some(crate::LabelOracle::Invalid(old)) => {
                    add_candidates(cand, &mut old.labels.iter().copied());
                }
                _ => {}
            }
        }
        for (cand, labels) in &tableau_labels {
            if unsatisfiable_idxs.contains(cand) {
                continue;
            }
            let limited = global_deadline.is_some() || per_pair_timeout.is_some();
            if let Some(crate::LabelOracle::Invalid(old)) = label_cache.get(*cand)
                && prepared
                    .invalid_models
                    .settles(reported.class_id(*cand), old)
            {
                let marker = u32::try_from(*cand).expect("class index fits in u32");
                stats.timed_out_pairs += 1;
                stats.timed_out_pair_ids.push((marker, marker));
                prepared.invalid_models.note_refused();
            }
            // #896: here the main tableau's `Sat` need not be a model either, so an absent
            // label means nothing: ask every super the walk could not see, up to the
            // class's allowance.
            if let Some(crate::LabelOracle::Invalid(old)) = label_cache.get(*cand)
                && !old.settled.load(std::sync::atomic::Ordering::Relaxed)
            {
                let own_id = reported.class_id(*cand);
                let own = closure.subsumers_count(own_id);
                let mut ask: Vec<_> = old.labels.iter().copied().collect();
                // The main tableau's labels first, while the allowance lasts.
                let hints = labels.iter().filter_map(|&id| reported.report_pos(id));
                let unseen =
                    (0..n).filter(|&sup| closure.subsumers_count(reported.class_id(sup)) >= own);
                for sup in hints.chain(unseen).filter(|sup| sup != cand) {
                    let sup_id = reported.class_id(sup);
                    if unsatisfiable_idxs.contains(&sup)
                        || defined_set.contains(&sup)
                        || closure.contains(own_id, sup_id)
                    {
                        continue;
                    }
                    match old.next_pair(sup_id, !limited) {
                        crate::InvalidPair::Test => ask.push(sup_id),
                        crate::InvalidPair::RecordCut => {
                            stats.timed_out_pairs += 1;
                            push_undecided_pair(&mut stats, &reported, own_id, sup_id);
                            prepared.invalid_models.note_refused();
                            break;
                        }
                        crate::InvalidPair::Skip => break,
                    }
                }
                ask.sort_unstable();
                ask.dedup();
                add_candidates(*cand, &mut ask.into_iter());
                continue;
            }
            add_candidates(*cand, &mut labels.iter().copied());
        }
        // Drop pairs the built hierarchy already implies: one descendants-BFS
        // per sup THAT HAS PAIRS (the old shape did this for every swept sup).
        let mut todo: Vec<(usize, usize)> = Vec::new();
        for (sup, cands) in by_sup {
            if global_deadline.is_some_and(|gd| Instant::now() >= gd) {
                // Same invariant-safe marker + bail as the sweep above.
                let sm = u32::try_from(sup).expect("class index fits in u32");
                stats.timed_out_pairs += 1;
                stats.timed_out_pair_ids.push((sm, sm));
                break;
            }
            let mut known: std::collections::HashSet<usize> = std::collections::HashSet::new();
            let mut frontier = direct_children[sup].clone();
            while let Some(c) = frontier.pop() {
                if known.insert(c) {
                    frontier.extend(direct_children[c].iter().copied());
                }
            }
            todo.extend(
                cands
                    .into_iter()
                    .filter(|c| !known.contains(c))
                    .map(|c| (c, sup)),
            );
        }
        let probe_results: Vec<(usize, usize, bool, ClassificationStats)> =
            crate::par_map_collect(&todo, |&(cand, sup)| {
                let cand_id = reported.class_id(cand);
                let sup_id = reported.class_id(sup);
                let mut local_stats = ClassificationStats::default();
                // Pass-through semantics: sup ∈ labels(cand) might be model
                // coincidence; verify via subsumes_via_tableau, exactly as the
                // sweep's pass-through arm.
                local_stats.label_cache_pass_through += 1;
                let subsumed = subsumes_via_tableau(
                    &prepared,
                    &reported,
                    cand_id,
                    sup_id,
                    sweep_budget,
                    global_deadline,
                    true,
                    &counting_relevant,
                    &mut local_stats,
                )
                .ok()
                .flatten()
                .unwrap_or(false);
                (cand, sup, subsumed, local_stats)
            });
        for (cand, sup, subsumed, sd) in probe_results {
            fold_probe_stats(&mut stats, sd);
            if subsumed && !direct_supers[cand].contains(&sup) {
                direct_supers[cand].push(sup);
                direct_children[sup].push(cand);
            }
        }
    }

    let empty_union = sweep_defined_unions(
        internal,
        &reported,
        &closure,
        &mut unsatisfiable_idxs,
        &mut direct_supers,
        &mut direct_children,
        &mut stats,
    );

    // Label-cache back-fold injection (Task 3, `RUSTDL_CLASSIFY_BACKFOLD`,
    // default OFF): consume `LabelOracle::Sat::derived_sups` — the entailed
    // defined-`∃` names `HyperEngine::backfold_derived` (Task 2) proved over
    // the branch-free, merge-enriched `sat(c)` graph — mirroring the
    // defined-SUB sweep directly above: a direct `direct_supers`/
    // `direct_children` push, **no `subsumes_via_tableau` call**. Must run
    // after `direct_supers`/`direct_children` are populated (tier walk +
    // both sweeps, above) and before the entailment-matrix BFS below, so the
    // BFS transitively propagates the injected edge like any other direct
    // super. See
    // `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md` §4.2/§7.5.
    inject_backfold_derived_sups(
        &label_cache,
        &closure,
        &reported,
        &mut direct_supers,
        &mut direct_children,
        &mut stats,
    );
    stats.sweep_wall_ms = elapsed_ms(t_sweeps);

    // Build the full entailment matrix. Three sources contribute:
    //
    // 1. **Closure seed.** Every saturation-derived subsumption is
    //    sound, so we copy `closure` straight in. This catches
    //    *same-tier* equivalences (e.g., `EquivalentClasses(A, B)`
    //    where both ranks tie at 2) that the top-down walk above
    //    misses by construction — the walk only looks at *placed*
    //    classes, and two same-tier classes don't see each other.
    // 2. **Reflexive + unsat-row trivial fill.**
    // 3. **Tableau-derived direct supers** from the top-down walk,
    //    transitively closed via BFS over `direct_supers`.
    let t_matrix = Instant::now();
    let mut entailed = EntailmentMatrix::new(n);
    let mut empty_super = false;
    // Reused BFS-visited buffer with per-row generation stamps: `visited_gen[j]
    // == gen` means "visited this row". Bumping `gen` resets it in O(1), avoiding
    // the O(n²) `vec![false; n]`-per-class allocation (fatal on 55k-class onts).
    let mut visited_gen = vec![0u32; n];
    let mut cur_gen: u32 = 0;
    for i in 0..n {
        if unsatisfiable_idxs.contains(&i) {
            // Row elided — `Classification::entails` supplies ⊥ ⊑ *.
            continue;
        }
        entailed.insert(i, i);
        // Closure seed.
        let i_id = reported.class_id(i);
        for j_id in closure.subsumers_of(i_id) {
            if let Some(j) = reported.report_pos(j_id) {
                entailed.insert(i, j);
                empty_super |= !unsatisfiable_idxs.is_empty() && unsatisfiable_idxs.contains(&j);
            }
        }
        // BFS over direct_supers starting from `i` to pick up the
        // tableau-derived transitive closure. The generation stamp descends
        // through each reached node exactly once — row `i` may already record
        // `j` from the closure seed above, but we still follow `direct_supers[j]`
        // to catch tableau-only ancestors of `j` off `i`'s closure ray.
        cur_gen += 1;
        let mut frontier: Vec<usize> = direct_supers[i].clone();
        while let Some(j) = frontier.pop() {
            if visited_gen[j] == cur_gen {
                continue;
            }
            visited_gen[j] = cur_gen;
            entailed.insert(i, j);
            for &k in &direct_supers[j] {
                if visited_gen[k] != cur_gen {
                    frontier.push(k);
                }
            }
        }
    }

    // Keep the hierarchy evidence from the original walk, including edges to
    // newly empty classes. Close downwards before inconsistency and reduction.
    if !stats.wedge_block_flagged_sat_classes.is_empty() && crate::wedge_recheck_flagged_enabled() {
        let budget = wedge_recheck_budget();
        // Start each clock on its worker. Node cap overrides are thread-local.
        // Apply verdicts in report order only after all readers finish.
        let results: Vec<_> =
            crate::par_map_collect(&stats.wedge_block_flagged_sat_classes, |iri| {
                let i = index[iri];
                let result =
                    recheck_class(&prepared, reported.class_id(i), global_deadline, budget);
                (i, result)
            });
        for (i, result) in results {
            stats.wedge_rechecked += 1;
            match result {
                Ok(Some(false)) => {
                    stats.wedge_changed += 1;
                    unsatisfiable_idxs.insert(i);
                }
                Ok(Some(true)) => {}
                Ok(None) | Err(ReasonError::NoVerdict) => {
                    stats.wedge_undecided += 1;
                    stats.timed_out_pairs += 1;
                    stats.cut_unsat_probes += 1;
                    let c = u32::try_from(i).expect("class index fits in u32");
                    stats.timed_out_pair_ids.push((c, c));
                }
                Err(e) => return Err(e),
            }
        }
    }
    // A bounded probe can prove P empty but stall on C even when the
    // saturation seed already proves C ⊑ P. Reduction drops empty columns,
    // so propagate that proof before the edge disappears (#842).
    // A newly proven empty filler can disappear from the pair walk (m1233),
    // whichever engine proved it, so the requirements are closed too.
    let guard_proof = unsatisfiable_idxs.iter().any(|&i| {
        matches!(
            label_cache.get(i),
            Some(crate::LabelOracle::Unsat {
                guard_refused: true
            })
        )
    });
    close_empty_classes(
        internal,
        &reported,
        &mut entailed,
        &mut unsatisfiable_idxs,
        n,
        stats.wedge_changed > 0 || empty_super || empty_union || guard_proof,
    );

    stats.matrix_wall_ms = elapsed_ms(t_matrix);

    let _ = top_level; // currently informational only

    // Snapshot timers are NESTED inside the label-cache / tier-walk phases (they
    // accumulate inside `decide` calls), so they are reported but deliberately
    // EXCLUDED from the phase sum below — subtracting them, as the old residual
    // `tier_walk_wall_ms` did, double-counted them.
    stats.snapshot_cache_build_wall_ms = prepared.snapshot_cache_build_wall_ms();
    stats.snapshot_replay_wall_ms = prepared.snapshot_cache_replay_wall_ms();
    // Phase 3a recon: per-class BackPropRisk diagnostic counts. Pure
    // instrumentation; does not affect the snapshot cache gate.
    stats.per_class_safe_count = prepared.per_class_safe_count();
    stats.per_class_unsafe_count = prepared.per_class_unsafe_count();
    // The leftover is NAMED (`unattributed_wall_ms`) instead of being folded into
    // a phase. It covers the class-IRI/index build, `analyze_fragment`, tier
    // grouping and the `Classification` assembly. A large value here means a
    // phase is missing a timer — which is precisely what the old residual
    // `tier_walk_wall_ms` concealed (`ore_ont_1028`: 7198 ms reported for an
    // 80 ms tier walk).
    let total_wall = elapsed_ms(classify_start);
    stats.unattributed_wall_ms = total_wall
        .saturating_sub(stats.saturate_wall_ms)
        .saturating_sub(stats.precheck_wall_ms)
        .saturating_sub(stats.prepare_wall_ms)
        .saturating_sub(stats.label_cache_build_wall_ms)
        .saturating_sub(stats.unsat_probe_wall_ms)
        .saturating_sub(stats.tier_walk_wall_ms)
        .saturating_sub(stats.sweep_wall_ms)
        .saturating_sub(stats.matrix_wall_ms);

    if probe_says_inconsistent(
        internal,
        &prepared,
        &reported,
        &unsatisfiable_idxs,
        n,
        &mut stats,
        false,
        probe_budget(),
    ) {
        let mut result = classify_inconsistent(classes, index, stats.fragment);
        if stats.wedge_rechecked > 0 {
            stats.inconsistent = true;
            result.stats = stats;
        }
        return Ok(result);
    }
    apply_test_cuts(&mut entailed, &mut stats, &classes, &unsatisfiable_idxs);
    stats.wedge_refire_cut |= prepared.wedge_refire_cut();
    stats.wedge_merge_churn_stops = prepared.wedge_merge_churn_stops();
    read_wedge_abox_blind(&mut stats, &prepared);
    read_invalid_models(&mut stats, &prepared);
    read_tbox_individuals_unseeded(&mut stats, &prepared);
    let mut c = Classification {
        classes,
        index,
        entailed,
        unsatisfiable_idxs,
        stats,
        direct_index: std::sync::OnceLock::new(),
        skip_covered_supers: false,
    };
    c.finish_hierarchy(internal, &reported, &prepared, global_deadline);
    Ok(c)
}

/// Defined-SUB sweep (cluster A; wine residual-31, 2026-06-07). The
/// defined-sup sweep above only tests pairs whose SUP is a defined class.
/// A union/covering-defined SUB `C ≡ D₁ ⊔ … ⊔ Dₙ` ⊑ a *primitive* sup X
/// (e.g. `Fruit ≡ NonSweetFruit ⊔ SweetFruit ⊑ EdibleThing`, where
/// `EdibleThing` is `SubClassOf`-only) is missed by BOTH the tier-walk (the
/// covering subsumption isn't in the EL closure) AND the defined-sup sweep
/// (X is primitive). Recover it soundly *by construction*: if the sound EL
/// closure has `Dᵢ ⊑ X` for EVERY disjunct, then `C ⊑ ⊔Dᵢ ⊑ X`. So the
/// candidate sups are exactly the common closure-supersumers of the
/// disjuncts (`∩ᵢ subsumers(Dᵢ)`); each is a genuine entailment — added
/// directly, no tableau/wedge call (hence no per-pair-budget timeout risk).
/// See docs/classify-recovery-scope-2026-06-07.md.
///
/// An empty disjunct is below everything, so it is left out: the closure need not record all
/// its subsumers, nor always the same ones. If all are empty, so is `C`; returns whether that
/// added a class to `unsat`.
fn sweep_defined_unions(
    internal: &InternalOntology,
    reported: &ReportedClasses,
    closure: &owl_dl_saturation::Subsumers,
    unsat: &mut HashSet<usize>,
    direct_supers: &mut [Vec<usize>],
    direct_children: &mut [Vec<usize>],
    stats: &mut ClassificationStats,
) -> bool {
    let mut unions: Vec<(usize, Vec<usize>)> = Vec::new();
    for ax in &internal.axioms {
        let owl_dl_core::ontology::Axiom::EquivalentClasses(ids) = ax else {
            continue;
        };
        // Identify the named class `C` (an Atomic operand) and a union
        // operand whose disjuncts are all atomic.
        let mut name: Option<usize> = None;
        let mut disjuncts: Option<Vec<usize>> = None;
        for cid in ids {
            match internal.concepts.get(*cid) {
                // `report_pos` is `None` for a DKey filler; a `None` here (or in
                // any disjunct below) drops the axiom from the sweep, which only
                // ever omits a recovery — sound.
                owl_dl_core::ir::ConceptExpr::Atomic(cls) => name = reported.report_pos(*cls),
                owl_dl_core::ir::ConceptExpr::Or(ds) => {
                    let atoms: Option<Vec<usize>> = ds
                        .iter()
                        .map(|d| match internal.concepts.get(*d) {
                            owl_dl_core::ir::ConceptExpr::Atomic(dc) => reported.report_pos(*dc),
                            _ => None,
                        })
                        .collect();
                    if let Some(a) = atoms {
                        disjuncts = Some(a);
                    }
                }
                _ => {}
            }
        }
        let (Some(c), Some(ds)) = (name, disjuncts) else {
            continue;
        };
        if !ds.is_empty() {
            unions.push((c, ds));
        }
    }
    // A union of empty classes is empty, and can be a member of another one.
    let mut found_empty = false;
    loop {
        let before = unsat.len();
        for (c, ds) in &unions {
            if ds.iter().all(|d| unsat.contains(d)) {
                unsat.insert(*c);
            }
        }
        if unsat.len() == before {
            break;
        }
        found_empty = true;
    }
    for (c, ds) in unions {
        if unsat.contains(&c) {
            continue;
        }
        // Candidate sups = intersection of the disjuncts' closure-subsumers.
        let mut cand: Option<std::collections::HashSet<usize>> = None;
        for &d in ds.iter().filter(|d| !unsat.contains(d)) {
            let d_id = reported.class_id(d);
            let subs: std::collections::HashSet<usize> = closure
                .subsumers_of(d_id)
                .into_iter()
                .filter_map(|s| reported.report_pos(s))
                .collect();
            cand = Some(match cand {
                None => subs,
                Some(prev) => prev.intersection(&subs).copied().collect(),
            });
        }
        let c_id = reported.class_id(c);
        for x in cand.unwrap_or_default() {
            if x == c || unsat.contains(&x) {
                continue;
            }
            let x_id = reported.class_id(x);
            // Skip subsumptions already on `C`'s closure ray (the entailment
            // matrix seeds those) or already recorded.
            if closure.contains(c_id, x_id) || direct_supers[c].contains(&x) {
                continue;
            }
            stats.defined_sub_sweep_recovered += 1;
            direct_supers[c].push(x);
            direct_children[x].push(c);
        }
    }
    found_empty
}

/// Task 3 (label-cache back-fold): inject the entailed
/// [`crate::LabelOracle::Sat::derived_sups`] into the class hierarchy.
///
/// `derived_sups(c)` are names `HyperEngine::backfold_derived` (Task 2)
/// proved ENTAILED — not candidates — over `c`'s branch-free,
/// merge-enriched `sat` graph (see
/// `docs/superpowers/specs/2026-07-12-label-cache-backfold-design.md`
/// §1.2/§2). So, exactly like the defined-SUB sweep above
/// (`stats.defined_sub_sweep_recovered`), each is injected directly as a
/// `direct_supers`/`direct_children` edge — **no `subsumes_via_tableau`
/// call** — guarded only by dedup (`closure.contains` / already a direct
/// super). Must be called after `direct_supers`/`direct_children` are
/// populated by the tier walk + both sweeps, and before the
/// entailment-matrix transitive-closure BFS, so the BFS propagates the
/// injected edge like any other direct super.
///
/// A no-op when [`crate::classify_backfold_enabled`] is off (opt-out via
/// `RUSTDL_CLASSIFY_BACKFOLD=0`, default is ON since 2026-07-12): the
/// hierarchy is byte-identical to pre-Task-3 behaviour.
fn inject_backfold_derived_sups(
    label_cache: &[crate::LabelOracle],
    closure: &owl_dl_saturation::Subsumers,
    reported: &ReportedClasses,
    direct_supers: &mut [Vec<usize>],
    direct_children: &mut [Vec<usize>],
    stats: &mut ClassificationStats,
) {
    if !crate::classify_backfold_enabled() {
        return;
    }
    let n = direct_supers.len();
    for (c, oracle) in label_cache.iter().enumerate() {
        // Defensive: `direct_supers`/`direct_children` are report-position
        // indexed over `0..n`; the loop should never see `c >= n`
        // (label_cache.len() == n), but guard so a broken invariant is a skip,
        // never an index panic.
        if c >= n {
            continue;
        }
        let derived_sups = match oracle {
            crate::LabelOracle::Sat { derived_sups, .. } => derived_sups,
            // Proved from the clauses, whatever the graph is worth (#896).
            crate::LabelOracle::Invalid(old) => &old.derived_sups,
            _ => continue,
        };
        if derived_sups.is_empty() {
            continue;
        }
        let c_id = reported.class_id(c);
        for &d_id in derived_sups {
            // `derived_sups` are `ClassId`s: a DKey (or synthetic) has no report
            // position and is never an injectable sup.
            let Some(d) = reported.report_pos(d_id) else {
                continue;
            };
            if d == c {
                continue;
            }
            if closure.contains(c_id, d_id) || direct_supers[c].contains(&d) {
                continue;
            }
            stats.backfold_recovered += 1;
            direct_supers[c].push(d);
            direct_children[d].push(c);
        }
    }
}

/// Walk the partial hierarchy top-down to find class `c`'s direct
/// super-classes among the already-placed classes. Free function so
/// rayon workers can invoke it in parallel within a closure-rank
/// tier (the tier's members don't appear in each other's frontier
/// — `top_level` + `direct_children` are snapshots from before the
/// tier started).
///
/// Returns the set of most-specific placed classes that subsume `c`.
/// Mutates `stats` in place (the caller treats it as a delta and
/// merges into a global accumulator).
///
/// Where a prune rests on the trusted wedge label alone (no verification), only a
/// class in `c`'s closure row or label set can be accepted, so the walk marks those
/// and never queues any other: the rest are counted as pruned, not tested one by one.
#[allow(clippy::too_many_arguments)]
fn find_direct_parents_top_down(
    c: usize,
    reported: &ReportedClasses,
    closure: &owl_dl_saturation::Subsumers,
    prepared: &PreparedOntology,
    direct_supers: &[Vec<usize>],
    direct_children: &[Vec<usize>],
    top_level: &[usize],
    top_pos: &[u32],
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    label_cache: &[crate::LabelOracle],
    counting_relevant: &std::collections::HashSet<owl_dl_core::ClassId>,
    // #160: verify label-heuristic PRUNES instead of trusting them. Passed in
    // rather than read off `stats.fragment`, because the tier walk hands each
    // worker a fresh `ClassificationStats::default()` — and `OutOfFragment` is
    // the `#[default]`, so reading it here would enable verification for EVERY
    // ontology including `PureEl`, where the prune is sound by construction.
    verify_prunes: bool,
    stats: &mut ClassificationStats,
) -> Result<Vec<usize>, ReasonError> {
    let c_id = reported.class_id(c);
    let n = direct_supers.len();
    // Global-deadline fast-exit BEFORE cloning `top_level`: under a tight budget
    // most classes stay unplaced/top-level, so `top_level` can be ~n; cloning it
    // per class (`to_vec()` below) would be O(n²) even though every post-deadline
    // walk immediately bails. Return one (c,c) marker (invariant-safe: +1 count,
    // +1 id) to flag `c` incomplete. Sound — the partial hierarchy only omits.
    if global_deadline.is_some_and(|gd| Instant::now() >= gd) {
        let cu = u32::try_from(c).expect("class index fits in u32");
        stats.timed_out_pairs += 1;
        stats.timed_out_pair_ids.push((cu, cu));
        return Ok(Vec::new());
    }
    let trusted_labels = match label_cache.get(c) {
        // A proved label set needs no verification, and must not take a share of its budget.
        Some(crate::LabelOracle::Sat { labels, origin, .. })
            if origin.is_proved() || !verify_prunes =>
        {
            Some((labels, *origin))
        }
        _ => None,
    };
    // Classes that can still be accepted; all of them where nothing is pruned on trust.
    let mut possible: Vec<bool> = vec![trusted_labels.is_none(); n];
    let mut frontier: Vec<usize> = if let Some((labels, origin)) = trusted_labels {
        let mut tops: Vec<u32> = Vec::new();
        for id in closure
            .subsumers_of(c_id)
            .into_iter()
            .chain(labels.iter().copied())
        {
            if let Some(d) = reported.report_pos(id)
                && !std::mem::replace(&mut possible[d], true)
                && top_pos[d] != NOT_TOP_LEVEL
            {
                tops.push(top_pos[d]);
            }
        }
        // The order of `top_level`, as in the unfiltered walk.
        tops.sort_unstable();
        // `c` is not placed yet, so it is not in `top_level`.
        *stats.prunes_of(origin) += top_level.len() - tops.len();
        tops.into_iter().map(|p| top_level[p as usize]).collect()
    } else {
        top_level.to_vec()
    };
    // Phase 6: dedupe the walk. Dense subsumer lattices (e.g. GALEN's
    // 2748-class hierarchy) reach the same candidate via many parent
    // paths; without `visited`, each duplicate redoes closure.contains
    // + pushes its children + appends to accepted. The de-dup at the
    // bottom (`accepted.collect::<HashSet>()`) covered correctness but
    // not the redundant walk-time work, which the Phase 5 T3b probe
    // localized as 97% of GALEN classify wall
    // (`docs/phase5-downstream-probe.md`).
    let mut visited: Vec<bool> = vec![false; n];
    let mut accepted: Vec<usize> = Vec::new();
    while let Some(d) = frontier.pop() {
        if d == c || visited[d] {
            continue;
        }
        visited[d] = true;
        // Global-deadline bail: once the budget expires, abandon the REST of
        // `c`'s top-down walk instead of recording every remaining (c,d')
        // candidate. The old `continue` recorded one undecided pair per
        // frontier candidate — O(n) per class × n classes = O(n²) pairs
        // materialized into `timed_out_pair_ids` (ore_ont_3215: 1.3B pairs /
        // 23 GB / minutes past the deadline). Record ONE real undecided pair
        // (c,d) and `break`: bounded to ≤ n markers, keeps the
        // `undecided_pairs().len() == timed_out_pairs` invariant, flags the
        // hierarchy INCOMPLETE. Sound — the partial result only omits.
        if global_deadline.is_some_and(|gd| Instant::now() >= gd) {
            stats.timed_out_pairs += 1;
            stats.timed_out_pair_ids.push((
                u32::try_from(c).expect("class index fits in u32"),
                u32::try_from(d).expect("class index fits in u32"),
            ));
            break;
        }
        let d_id = reported.class_id(d);
        let subsumed = if closure.contains(c_id, d_id) {
            stats.saturation_subsumption_hits += 1;
            true
        } else {
            // Phase 7: per-class label heuristic — check the cache
            // before paying for `subsumes_via_tableau`.
            match label_cache.get(c) {
                Some(crate::LabelOracle::Sat { labels, origin, .. }) => {
                    if labels.contains(&d_id) {
                        // D ∈ C's labels: might be coincidence-of-model;
                        // verify via the existing per-pair path.
                        stats.label_cache_pass_through += 1;
                        subsumes_via_tableau(
                            prepared,
                            reported,
                            c_id,
                            d_id,
                            per_pair_timeout,
                            global_deadline,
                            true,
                            counting_relevant,
                            stats,
                        )?
                        .unwrap_or_default()
                    } else if verify_prunes && !origin.is_proved() && prepared.prune_gauge.pay() {
                        // #160: D ∉ C's labels is a sound non-subsumption ONLY if
                        // the completion is COMPLETE. Out of fragment it is not, so
                        // "absent from the model" can mean "never derived" rather
                        // than "does not hold" — the #66 error, committed one layer
                        // ABOVE where #66's remedy (inside `subsumes_via_tableau`)
                        // can act, which is why enabling that flag alone changed
                        // nothing. Verify instead of pruning — ADAPTIVELY (2026-09-26):
                        // blanket verification recovers +265 on 7 ontologies and DNFs
                        // 200 of 610, so the gauge pays by observed FLIP rate.
                        stats.label_cache_prunes_verified += 1;
                        {
                            use std::sync::atomic::Ordering::Relaxed;
                            prepared.prune_gauge.verified.fetch_add(1, Relaxed);
                        }
                        let t_verify = Instant::now();
                        let subsumed = subsumes_via_tableau(
                            prepared,
                            reported,
                            c_id,
                            d_id,
                            per_pair_timeout,
                            global_deadline,
                            false,
                            counting_relevant,
                            stats,
                        )?
                        .unwrap_or_default();
                        {
                            use std::sync::atomic::Ordering::Relaxed;
                            let us =
                                u64::try_from(t_verify.elapsed().as_micros()).unwrap_or(u64::MAX);
                            prepared.prune_gauge.spent_us.fetch_add(us, Relaxed);
                            if subsumed {
                                prepared.prune_gauge.flipped.fetch_add(1, Relaxed);
                            }
                        }
                        subsumed
                    } else {
                        // D ∉ C's labels: this completion graph is a
                        // counterexample model. Sound non-subsumption
                        // WHEN THE COMPLETION IS COMPLETE (in fragment).
                        *stats.prunes_of(*origin) += 1;
                        false
                    }
                }
                Some(crate::LabelOracle::Unsat { .. }) => {
                    // C is unsatisfiable: vacuously subsumes every D.
                    true
                }
                Some(crate::LabelOracle::Invalid(inv)) => {
                    stats.label_cache_misses += 1;
                    invalid_class_pair(
                        inv,
                        prepared,
                        reported,
                        (c_id, d_id),
                        per_pair_timeout,
                        (global_deadline, per_pair_timeout),
                        counting_relevant,
                        stats,
                    )?
                }
                Some(crate::LabelOracle::NoVerdict) | None => {
                    // Cache missing — fall through to per-pair.
                    stats.label_cache_misses += 1;
                    subsumes_via_tableau(
                        prepared,
                        reported,
                        c_id,
                        d_id,
                        per_pair_timeout,
                        global_deadline,
                        true,
                        counting_relevant,
                        stats,
                    )?
                    .unwrap_or_default()
                }
            }
        };
        if !subsumed {
            continue;
        }
        for &k in &direct_children[d] {
            if visited[k] {
                continue;
            }
            if possible[k] {
                frontier.push(k);
            } else if let Some((_, origin)) = trusted_labels {
                visited[k] = true;
                *stats.prunes_of(origin) += 1;
            }
        }
        accepted.push(d);
    }
    // Prune `accepted` to the most-specific entries: drop any
    // candidate that has a strict descendant also in `accepted`.
    // `visited` guarantees `accepted` has no duplicates, so we skip
    // the final HashSet-dedup ceremony that the pre-Phase-6 path used.
    let direct_parents: Vec<usize> = accepted
        .iter()
        .copied()
        .filter(|&d| {
            !accepted.iter().any(|&e| {
                e != d
                    && (closure.contains(reported.class_id(e), reported.class_id(d))
                        || direct_supers[e].contains(&d))
            })
        })
        .collect();
    Ok(direct_parents)
}

/// #896: decide `sub ⊑ sup` where `sub`'s label model is invalid and nothing took its
/// place. Each pair is tested as after a wedge timeout, up to the class's allowance
/// ([`crate::InvalidLabels::next_pair`]); past it the class is recorded as undecided once.
/// `limits`: the global deadline and the caller's per-pair limit. With neither, the number
/// of pairs has no limit; the time for retries always has one.
#[allow(clippy::too_many_arguments)]
fn invalid_class_pair(
    labels: &crate::InvalidLabels,
    prepared: &PreparedOntology,
    reported: &ReportedClasses,
    (sub, sup): (owl_dl_core::ClassId, owl_dl_core::ClassId),
    budget: Option<std::time::Duration>,
    limits: (Option<Instant>, Option<std::time::Duration>),
    counting_relevant: &std::collections::HashSet<owl_dl_core::ClassId>,
    stats: &mut ClassificationStats,
) -> Result<bool, ReasonError> {
    let unlimited = limits.0.is_none() && limits.1.is_none();
    if prepared.invalid_models.settles(sub, labels) {
        stats.timed_out_pairs += 1;
        push_undecided_pair(stats, reported, sub, sup);
        prepared.invalid_models.note_refused();
    }
    match labels.next_pair(sup, unlimited) {
        crate::InvalidPair::Test => Ok(subsumes_via_tableau(
            prepared,
            reported,
            sub,
            sup,
            budget,
            limits.0,
            true,
            counting_relevant,
            stats,
        )?
        .unwrap_or_default()),
        crate::InvalidPair::RecordCut => {
            stats.timed_out_pairs += 1;
            push_undecided_pair(stats, reported, sub, sup);
            prepared.invalid_models.note_refused();
            Ok(false)
        }
        crate::InvalidPair::Skip => Ok(false),
    }
}

/// The `top_pos` entry of a class that is not in `top_level`.
const NOT_TOP_LEVEL: u32 = u32::MAX;

/// The positions `0..n` in two groups to work through one after the other: `first`, and the
/// others.
fn first_then_rest(first: impl Iterator<Item = usize>, n: usize) -> [Vec<usize>; 2] {
    let first: Vec<usize> = first.collect();
    let mut is_first = vec![false; n];
    for &i in &first {
        is_first[i] = true;
    }
    [first, (0..n).filter(|&i| !is_first[i]).collect()]
}

/// What the defined-sup sweep needs to list a sup's candidate subs without testing every
/// class against it, where a prune rests on the trusted wedge label alone.
struct SweepIndex {
    /// Sweep slot of a report position (`u32::MAX`: not a swept sup).
    slot: Vec<u32>,
    /// Per slot, the classes whose trusted label set holds the sup, ascending.
    label_holders: Vec<Vec<u32>>,
    /// Per slot, the classes the closure already puts below the sup.
    closure_subs: Vec<Vec<u32>>,
    /// Satisfiable classes with a wedge label set.
    labelled: Holders,
    /// Satisfiable classes with a proven row.
    proven: Holders,
    /// Satisfiable classes with the main tableau's model.
    tableau: Holders,
    /// Satisfiable classes with an element in the shared model.
    shared: Holders,
    /// Satisfiable classes without one: probed against every sup. Ascending.
    unlabelled: Vec<u32>,
}

impl SweepIndex {
    fn build(
        sups: &[usize],
        reported: &ReportedClasses,
        closure: &owl_dl_saturation::Subsumers,
        label_cache: &[crate::LabelOracle],
        unsat: &HashSet<usize>,
    ) -> Self {
        let n = reported.len();
        let mut slot = vec![u32::MAX; n];
        for (s, &sup) in sups.iter().enumerate() {
            slot[sup] = u32::try_from(s).expect("class index fits in u32");
        }
        let mut index = Self {
            slot,
            label_holders: vec![Vec::new(); sups.len()],
            closure_subs: vec![Vec::new(); sups.len()],
            labelled: Holders::new(n),
            proven: Holders::new(n),
            tableau: Holders::new(n),
            shared: Holders::new(n),
            unlabelled: Vec::new(),
        };
        let slot_of = |slot: &[u32], id| {
            let s = slot[reported.report_pos(id)?];
            (s != u32::MAX).then_some(s as usize)
        };
        for cand in (0..n).filter(|cand| !unsat.contains(cand)) {
            let cand_u32 = u32::try_from(cand).expect("class index fits in u32");
            for id in closure.subsumers_of(reported.class_id(cand)) {
                if let Some(s) = slot_of(&index.slot, id) {
                    index.closure_subs[s].push(cand_u32);
                }
            }
            if let Some(crate::LabelOracle::Sat { labels, origin, .. }) = label_cache.get(cand) {
                match origin {
                    crate::LabelOrigin::Wedge => &mut index.labelled,
                    crate::LabelOrigin::ProvenRow => &mut index.proven,
                    crate::LabelOrigin::MainTableau => &mut index.tableau,
                    crate::LabelOrigin::SharedModel => &mut index.shared,
                }
                .insert(cand);
                for &id in labels {
                    if let Some(s) = slot_of(&index.slot, id) {
                        index.label_holders[s].push(cand_u32);
                    }
                }
            } else {
                index.unlabelled.push(cand_u32);
            }
        }
        index
    }

    /// The candidates to probe against `sup`, ascending, and how many others their
    /// label sets prune. `known[i] == stamp` marks the classes already below `sup` (and `sup`).
    fn candidates(&self, sup: usize, known: &mut [u32], stamp: u32) -> (Vec<usize>, Pruned) {
        let s = self.slot[sup] as usize;
        for &sub in &self.closure_subs[s] {
            known[sub as usize] = stamp;
        }
        let mut candidates: Vec<usize> = self.label_holders[s]
            .iter()
            .chain(&self.unlabelled)
            .map(|&cand| cand as usize)
            .filter(|&cand| known[cand] != stamp)
            .collect();
        candidates.sort_unstable();
        let pruned = Pruned {
            wedge: self.labelled.left(&candidates, known, stamp),
            proven: self.proven.left(&candidates, known, stamp),
            tableau: self.tableau.left(&candidates, known, stamp),
            shared: self.shared.left(&candidates, known, stamp),
        };
        (candidates, pruned)
    }
}

/// How many classes a label set pruned, by where the set came from.
struct Pruned {
    wedge: usize,
    proven: usize,
    tableau: usize,
    shared: usize,
}

/// A set of classes with its size.
struct Holders {
    has: Vec<bool>,
    len: usize,
}

impl Holders {
    fn new(n: usize) -> Self {
        Self {
            has: vec![false; n],
            len: 0,
        }
    }

    fn insert(&mut self, class: usize) {
        self.len += usize::from(!std::mem::replace(&mut self.has[class], true));
    }

    /// How many are neither probed nor known. No probed class is known.
    fn left(&self, probed: &[usize], known: &[u32], stamp: u32) -> usize {
        if self.len == 0 {
            return 0;
        }
        let probed = probed.iter().filter(|&&c| self.has[c]).count();
        let known = known
            .iter()
            .zip(&self.has)
            .filter(|&(&k, &has)| has && k == stamp)
            .count();
        self.len - known - probed
    }
}

/// Phase 0 bound-the-tail exploration (diagnostic): record the main-tableau
/// outcome of a wedge STALL fallthrough. `outcome`: `Some(true)` = subsumed
/// (rescue), `Some(false)` = not-subsumed, `None` = no-verdict/timeout.
fn record_fallthrough_outcome(
    stats: &mut ClassificationStats,
    gauge: &crate::StallTailGauge,
    stall_fallthrough: bool,
    stall_diverged: bool,
    outcome: Option<bool>,
) {
    if !stall_fallthrough {
        return;
    }
    match outcome {
        Some(true) => {
            stats.fallthrough_subsumed += 1;
            if stall_diverged {
                stats.fallthrough_subsumed_diverged += 1;
            } else {
                // #139 gauge: a plain-stall RESCUE — the evidence the adaptive
                // bound's pay/skip decision runs on.
                gauge
                    .rescued
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            }
        }
        Some(false) => stats.fallthrough_notsubsumed += 1,
        None => stats.fallthrough_noverdict += 1,
    }
}

/// Records an undecided (timed-out) pair in **report-position** space.
///
/// `subsumes_via_tableau` works in `ClassId` space, but
/// [`ClassificationStats::timed_out_pair_ids`] is read back by
/// [`Classification::undecided_pairs`] as indices into
/// `Classification::classes`. Pushing raw `ClassId` indices there mislabels
/// (or panics on) the reported pair as soon as a `DKey` id sits below a user
/// class.
///
/// # Panics
///
/// Both ids always originate from `ReportedClasses::class_id`, which only ever
/// yields reportable classes, so `report_pos` is `Some` by construction.
/// Panicking rather than skipping keeps the anytime invariant
/// `undecided_pairs().len() == timed_out_pairs` (asserted by
/// `undecided_pairs_reports_timed_out_subsumptions`) exact — a silent skip
/// here would break it.
fn push_undecided_pair(
    stats: &mut ClassificationStats,
    reported: &ReportedClasses,
    sub: owl_dl_core::ClassId,
    sup: owl_dl_core::ClassId,
) {
    let i = reported
        .report_pos(sub)
        .expect("undecided sub is a reportable class");
    let j = reported
        .report_pos(sup)
        .expect("undecided sup is a reportable class");
    stats.timed_out_pair_ids.push((
        u32::try_from(i).expect("class index fits in u32"),
        u32::try_from(j).expect("class index fits in u32"),
    ));
}

/// Helper: ask the tableau whether `sub ⊑ sup`. Counts the call in
/// `stats`, honours `per_pair_timeout`, returns:
/// - `Ok(Some(true))` — subsumption holds
/// - `Ok(Some(false))` — refuted (sat verdict on `sub ⊓ ¬sup`)
/// - `Ok(None)` — timed out (counted as `timed_out_pairs`)
#[allow(clippy::too_many_arguments)]
fn subsumes_via_tableau(
    prepared: &PreparedOntology,
    reported: &ReportedClasses,
    sub: owl_dl_core::ClassId,
    sup: owl_dl_core::ClassId,
    per_pair_timeout: Option<std::time::Duration>,
    global_deadline: Option<Instant>,
    trust_sat: bool,
    counting_relevant: &std::collections::HashSet<owl_dl_core::ClassId>,
    stats: &mut ClassificationStats,
) -> Result<Option<bool>, ReasonError> {
    // Issue #66 (`RUSTDL_CLASSIFY_VERIFY_REFUTATIONS`, default OFF). Out of the
    // fragment where the wedge's `Sat` verdict is complete BY CONSTRUCTION,
    // trusting it can silently drop a real subsumption — `classify` omitted
    // `Cap ⊑ VE` while `rustdl subclass` on the SAME binary proved it. When the
    // flag is on, withdraw the trust and let the pair fall through to the tableau.
    //
    // #584 item 1: on every fragment but `PureEl`. This used to read "only
    // `OutOfFragment`", with `Horn` exempt on the premise "the Horn fixpoint carries
    // `Horn`", which #124 refuted. Every caller passes a fresh `default()` stats whose
    // fragment is `OutOfFragment`, and `PureEl` returns on the saturation fast path
    // before any caller runs, so both forms of this gate behave the same: `Horn` was
    // already verified here, and the `PureEl` arm is a guard no input takes (Fable
    // review of #584; no sabotage can tell the two apart).
    let trust_sat = trust_sat
        && (!crate::classify_verify_refutations_enabled()
            || matches!(stats.fragment, FragmentClassification::PureEl));

    // Phase 1b snapshot-replay shortcut. When RUSTDL_SNAPSHOT_CAPTURE
    // is ON AND the ontology is BackPropRisk::Safe, consult the per-class
    // snapshot cache before the wedge. A snapshot for `sub` is built on
    // first query and reused across all subsequent (sub, *) probes; the
    // replay re-runs `decide` on the seeded engine state with `¬sup`
    // injected, returning Subsumed/NotSubsumed/BackPropAborted/Stalled.
    //
    // Phase 1b ships full-re-run (no rule-firing skip) — correctness
    // equivalent to the wedge; perf wins wait for Phase 1b.5 lazy
    // expansion. Sound by spec §4.2 Inv-1 + the runtime sentinel at
    // §4.3. Flag-OFF or Unsafe-ontology: try_replay returns None and
    // execution falls through to the wedge unchanged.
    //
    // #896: the snapshot's graph is not checked, so nothing is taken from it, in either
    // direction, when unchecked models are not to be trusted.
    if crate::snapshot_capture_enabled() && !crate::wedge_distrust_invalid_enabled() {
        // Snapshot replay uses the wedge's fresh_q injection pattern
        // (root-scoped ¬sup: `fresh_q ⊓ sup → ⊥`). Caller passes just
        // (sub, sup); the SnapshotCache internals build the q-gated
        // clause. T6 recon: the global `sup(x) → ⊥` encoding triggered
        // 25,333 FPs on GALEN because successor labels matched arbitrary
        // sups. Defined-sup support is Phase 1b.5 / Phase 1c work.
        if let Some(verdict) = prepared.snapshot_replay(sub, sup) {
            stats.snapshot_replay_used += 1;
            match verdict {
                owl_dl_tableau::ReplayVerdict::Subsumed => {
                    stats.snapshot_replay_subsumed += 1;
                    return Ok(Some(true));
                }
                owl_dl_tableau::ReplayVerdict::NotSubsumed
                    if trust_sat && crate::hyper_trust_sat_enabled() =>
                {
                    stats.snapshot_replay_not_subsumed += 1;
                    return Ok(Some(false));
                }
                owl_dl_tableau::ReplayVerdict::BackPropAborted => {
                    stats.snapshot_replay_aborts += 1;
                    // fall through to wedge
                }
                _ => {
                    // NotSubsumed without trust_sat, or Stalled — fall through.
                    stats.snapshot_cache_falls_through += 1;
                }
            }
        } else {
            // Flag ON but cache returned None: Unsafe ontology OR snapshot
            // build failed for `sub` (Unsat/Stalled on `sub` alone).
            stats.snapshot_cache_falls_through += 1;
        }
    }

    // H4 sound-accelerator wedge: try the hyper engine first. An
    // `Unsat` (subsumption-holds) verdict is sound for any ontology
    // (see docs/hypertableau-h4-scoping.md §0), so trust it and skip
    // the (slow, sometimes timing-out) tableau. HF5 extends this with
    // `Sat`→not-subsumed under `RUSTDL_HYPERTABLEAU_TRUST_SAT` — sound
    // only when the engine is complete on the workload (corpus-verified
    // both-direction Konclude agreement; off-corpus risky). A non-proof
    // / `Stalled` falls through to the tableau. No-op when the wedge
    // is off.
    //
    // The `trust_sat` parameter is a per-call override of the global
    // `RUSTDL_HYPERTABLEAU_TRUST_SAT` flag. The main top-down walk
    // passes `true` (fast classify of the regular hierarchy). The
    // defined-sup sweep passes `false`: the wedge is incomplete on the
    // functional-role + ≥n-with-disjointness patterns that defined
    // classes (`EquivalentClasses(Name, ComplexExpr)`) exercise, so
    // its `NotSubsumed` would silently drop real entailments (109
    // MISSED on GALEN, 27 on notgalen all traced to this).
    // Compute effective deadline for the wedge: honours both the
    // per-pair timeout and any global wall-clock deadline.
    let hyper_deadline = effective_deadline(global_deadline, per_pair_timeout);
    let wedge_start = Instant::now();
    let (mut verdict, abox_blind, wedge_timeout) =
        prepared.hyper_decide_blind(sub, sup, hyper_deadline);
    let wedge_elapsed_ms = u64::try_from(wedge_start.elapsed().as_millis()).unwrap_or(u64::MAX);
    // ─── BEGIN report-position ↔ ClassId conversion boundary ─────────────
    // Genuinely id space, and it never leaves it: `pairs_per_sub` is a
    // diagnostic histogram keyed by raw `ClassId` index whose keys are only
    // ever summed/merged (`owl-dl-cli` reports quantiles of the VALUES and
    // never maps a key back to a class). No report position is involved.
    *stats.pairs_per_sub.entry(sub.index()).or_insert(0) += 1;
    // ─── END report-position ↔ ClassId conversion boundary ───────────────
    let bucket = match wedge_elapsed_ms {
        0 => 0,
        1 => 1,
        2..=4 => 2,
        5..=9 => 3,
        10..=19 => 4,
        20..=49 => 5,
        50..=99 => 6,
        100..=999 => 7,
        _ => 8,
    };
    stats.wedge_cost_histogram_ms[bucket] += 1;
    let mut was_fast_refuted = false;
    let mut counting_verified = false;
    // #896: past the time for gaps the countermodel is used like any other, so that no more
    // is lost than without the flag, and the pair is recorded as cut.
    let mut uncovered = verdict == crate::HyperVerdict::UncoveredModel;
    if uncovered {
        let pairs = &prepared.invalid_models.pairs;
        pairs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        if !prepared.invalid_models.may_retry(sub, true) {
            stats.timed_out_pairs += 1;
            push_undecided_pair(stats, reported, sub, sup);
            prepared.invalid_models.note_refused();
            verdict = crate::HyperVerdict::NotSubsumed;
            uncovered = false;
        }
    }
    match verdict {
        crate::HyperVerdict::Subsumed => {
            stats.hyper_proven_pairs += 1;
            return Ok(Some(true));
        }
        crate::HyperVerdict::NotSubsumed if trust_sat && crate::hyper_trust_sat_enabled() => {
            // Phase 2: counting-pair verification. If either side is
            // data-counting-relevant, the wedge `NotSubsumed` is untrusted
            // (the wedge has no `card_sat`); fall through to the main
            // tableau, which runs `concrete_domain_clash`. Sound: only
            // swaps a trusted wedge `Sat` for the complete path.
            if counting_relevant.contains(&sub) || counting_relevant.contains(&sup) {
                counting_verified = true;
                // fall through to the tableau probe (no early return).
            } else {
                // Phase 1 selective verification: a wedge `NotSubsumed`
                // returned in < `RUSTDL_HYPER_TRUST_SAT_MIN_MS` is more
                // likely "didn't try hard enough" than a genuine satisfying
                // model. Fall through to the tableau in that case; trust
                // the verdict only when the wedge took at least the
                // threshold. Setting the env var to 0 restores pre-Phase-1
                // behaviour (trust every NotSubsumed verdict).
                let threshold = crate::hyper_trust_sat_min_ms();
                if abox_blind && crate::classify_wedge_abox_demote_enabled() {
                    // #533: the model touches a nominal while some `ABox` fact did
                    // not apply in it, so it may not be a model of the full
                    // `KB`. Demoted: the main tableau, which seeds the `ABox`,
                    // decides the pair. Sound: only swaps a trusted `Sat` for the
                    // complete path.
                    prepared.note_abox_blind_pair(true);
                } else if threshold == 0 || wedge_elapsed_ms >= threshold {
                    if abox_blind {
                        // #533: trusted anyway; classify reports `wedge_abox_blind`.
                        prepared.note_abox_blind_pair(false);
                    }
                    stats.hyper_refuted_pairs += 1;
                    return Ok(Some(false));
                } else {
                    stats.hyper_refuted_fast_pairs += 1;
                    was_fast_refuted = true;
                    // fall through to the tableau probe below; if the tableau
                    // returns Subsumed, bump hyper_refuted_fast_flipped_pairs.
                }
            }
        }
        // #139: the SAME argument as bound-the-tail below, for a wedge stall that did
        // not formally diverge. Measured on the reporter's ontology (PMD core, 1375
        // classes): the stall fallthrough ran 71 460 times and RESCUED 19 — 0.027%.
        // Each non-rescue burns the full per-pair budget and then defaults to "not
        // subsumed" anyway, which is ~7 100 CPU-seconds of the 13 750 the run costs.
        // `fallthrough_subsumed / fallthrough_ran` is the ratio this repo already
        // instrumented to decide exactly this. Sound for the same reason: skipping only
        // ever yields "not subsumed" — a MISS at worst, never an FP — and the pair is
        // counted as timed-out so the INCOMPLETE banner stays honest.
        // #139, ADAPTIVE since 2026-09-24 (was a blanket skip): consult the live
        // run-wide rescue-rate gauge. Pay while the sample is small or the rate
        // is at/above the floor, and probe every K-th skip so evidence keeps
        // flowing — `ore_ont_8273` (97 rescues, all forfeited by the blanket
        // skip) is the acceptance case for the pay side; the #139 reporter's
        // ontology (19 rescues in 71k stalls) is the acceptance case for the
        // skip side. Sound either way: a skip only ever yields "not subsumed".
        crate::HyperVerdict::Unknown
            if crate::bound_stall_tail_enabled() && !prepared.stall_gauge.pay() =>
        {
            stats.stall_tail_skips += 1;
            stats.timed_out_pairs += 1;
            push_undecided_pair(stats, reported, sub, sup);
            return Ok(None);
        }
        crate::HyperVerdict::UnknownDiverged if crate::bound_diverged_tail_enabled() => {
            // Bound-the-tail: the wedge diverged (thrashed at saturated depth) on
            // this pair; the main-tableau fallthrough would re-thrash it and
            // default to "not subsumed" anyway. Skip it. Sound: only ever yields
            // "not subsumed" (a MISS at worst — never an FP). Counted as a
            // timed-out pair so the INCOMPLETE banner stays honest.
            stats.diverged_tail_skips += 1;
            stats.timed_out_pairs += 1;
            push_undecided_pair(stats, reported, sub, sup);
            return Ok(None);
        }
        // #896: the countermodel is no evidence, so the main tableau decides, unless
        // such retries keep failing.
        crate::HyperVerdict::InvalidModel => {
            use std::sync::atomic::Ordering::Relaxed;
            prepared.invalid_models.pairs.fetch_add(1, Relaxed);
            if !prepared.invalid_models.may_retry(sub, false) {
                stats.timed_out_pairs += 1;
                push_undecided_pair(stats, reported, sub, sup);
                prepared.invalid_models.note_refused();
                return Ok(None);
            }
        }
        _ => {}
    }
    let _charge = uncovered.then(|| prepared.invalid_models.gap_retry());
    let retry_started =
        (uncovered || verdict == crate::HyperVerdict::InvalidModel).then(Instant::now);
    let _command = retry_started.and_then(|_| prepared.invalid_models.charge_command());
    let tableau_budget = if retry_started.is_some() {
        let repair = &prepared.invalid_models;
        Some(repair.retry_budget(per_pair_timeout, uncovered))
    } else {
        per_pair_timeout
    };
    let note_cut = || {
        if let Some(started) = retry_started {
            prepared.invalid_models.note_cut(sub, started);
        }
    };
    // Phase 0 rescue-rate instrumentation (diagnostic): does the main-tableau
    // fallthrough RESCUE a wedge STALL (return Subsumed)? A stall fallthrough is
    // a wedge Unknown/UnknownDiverged reaching the tableau (NOT a fast-refute /
    // counting-verify, which legitimately need the tableau). Split by divergence.
    let stall_fallthrough = matches!(
        verdict,
        crate::HyperVerdict::Unknown | crate::HyperVerdict::UnknownDiverged
    );
    let stall_diverged = matches!(verdict, crate::HyperVerdict::UnknownDiverged);
    if stall_fallthrough {
        stats.fallthrough_ran += 1;
        if stall_diverged {
            stats.fallthrough_from_diverged += 1;
        } else {
            // #139 gauge: a PAID plain-stall fallthrough (diverged stalls are
            // the other flag's stratum and carry zero measured rescues).
            prepared
                .stall_gauge
                .ran
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let build = move |pool: &mut ConceptPool| {
        let sub_concept = pool.atomic(sub);
        let super_concept = pool.atomic(sup);
        let not_super = pool.not(super_concept);
        pool.and(vec![sub_concept, not_super])
    };
    // Use effective_deadline so that a global wall-clock budget bounds the
    // tableau probe even when per_pair_timeout is None (global-only mode).
    match effective_deadline(global_deadline, tableau_budget) {
        None => {
            let sat = match prepared.decide_classify_raw(build) {
                Ok(Some(sat)) => sat,
                // #584 (Fable review): a deadline-free probe cut by the node cap
                // (`RUSTDL_MAX_NODES`) is undecided, the sound "not subsumed", and is
                // RECORDED like the budgeted arm's cut. `decide_classify` folded it
                // into "satisfiable" with nothing counted, a silent miss that broke
                // `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS`'s "flag on and
                // `trusted_sat_refutations == 0`" claim under `--pair-timeout-ms 0`.
                Ok(None) => {
                    stats.timed_out_pairs += 1;
                    push_undecided_pair(stats, reported, sub, sup);
                    note_cut();
                    record_fallthrough_outcome(
                        stats,
                        &prepared.stall_gauge,
                        stall_fallthrough,
                        stall_diverged,
                        None,
                    );
                    return Ok(None);
                }
                // #462: a deadline-free `NoVerdict`: the pair is undecided (the sound
                // "not subsumed"), counted apart from the depth-cap cut. It used to
                // abort classify.
                Err(crate::ReasonError::NoVerdict) => {
                    stats.timed_out_pairs += 1;
                    stats.no_verdict_pairs += 1;
                    push_undecided_pair(stats, reported, sub, sup);
                    note_cut();
                    record_fallthrough_outcome(
                        stats,
                        &prepared.stall_gauge,
                        stall_fallthrough,
                        stall_diverged,
                        None,
                    );
                    return Ok(None);
                }
                Err(e) => return Err(e),
            };
            stats.tableau_subsumption_calls += 1;
            stats.recovered_wedge_timeouts += usize::from(wedge_timeout);
            let subsumed = !sat;
            if was_fast_refuted && subsumed {
                stats.hyper_refuted_fast_flipped_pairs += 1;
            }
            if counting_verified && subsumed {
                stats.counting_verified_pairs += 1;
            }
            record_fallthrough_outcome(
                stats,
                &prepared.stall_gauge,
                stall_fallthrough,
                stall_diverged,
                Some(subsumed),
            );
            Ok(Some(subsumed))
        }
        Some(deadline) => {
            // Robustness: a `ReasonError::NoVerdict` (tableau internal
            // cap, e.g. on large workloads like SIO) is treated as a
            // sound timeout — the pair defaults to "not subsumed"
            // (sound under-approximation), counted in `timed_out_pairs`.
            // Crashing classify on a single oversized pair is worse
            // than under-reporting the subsumption.
            match prepared.decide_classify_with_deadline(deadline, build) {
                Ok(Some(sat)) => {
                    stats.tableau_subsumption_calls += 1;
                    stats.recovered_wedge_timeouts += usize::from(wedge_timeout);
                    let subsumed = !sat;
                    if was_fast_refuted && subsumed {
                        stats.hyper_refuted_fast_flipped_pairs += 1;
                    }
                    if counting_verified && subsumed {
                        stats.counting_verified_pairs += 1;
                    }
                    record_fallthrough_outcome(
                        stats,
                        &prepared.stall_gauge,
                        stall_fallthrough,
                        stall_diverged,
                        Some(subsumed),
                    );
                    Ok(Some(subsumed))
                }
                Ok(None) | Err(crate::ReasonError::NoVerdict) => {
                    stats.timed_out_pairs += 1;
                    stats.depth_capped_pairs += usize::from(crate::last_probe_depth_capped());
                    // #475: a budgeted probe whose saturation stalled is the #462
                    // signal, not a depth cut (exclusive with `depth_capped`).
                    stats.no_verdict_pairs += usize::from(crate::last_probe_stalled());
                    push_undecided_pair(stats, reported, sub, sup);
                    note_cut();
                    record_fallthrough_outcome(
                        stats,
                        &prepared.stall_gauge,
                        stall_fallthrough,
                        stall_diverged,
                        None,
                    );
                    Ok(None)
                }
                Err(other) => Err(other),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;
    use std::collections::BTreeSet;
    use std::fmt::Write as _;
    use std::io::Cursor;

    fn parse(src: &str) -> SetOntology<RcStr> {
        let mut reader = Cursor::new(src);
        let (ontology, _prefixes) =
            read(&mut reader, ParserConfiguration::default()).expect("fixture parses");
        ontology
    }

    /// #836: every conjunct of a required filler needs the same witness, at
    /// any depth. A union, a universal and a zero minimum require none.
    #[test]
    fn required_fillers_include_each_conjunct() {
        const SRC: &str = "Prefix(:=<http://ex/>) Ontology(
            SubClassOf(:S ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A :B
                ObjectMinCardinality(2 :r ObjectIntersectionOf(:C :D)))))
            SubClassOf(:S ObjectSomeValuesFrom(:r ObjectIntersectionOf(:A
                ObjectUnionOf(:U1 :U2) ObjectAllValuesFrom(:r :V)
                ObjectMinCardinality(0 :r :Z) ObjectComplementOf(:N))))
            SubClassOf(:S ObjectIntersectionOf(:P :Q)))";
        let internal = convert_ontology(&parse(SRC)).expect("convert");
        let reported = ReportedClasses::collect(&internal);
        let pos = |name: &str| {
            let iri = format!("http://ex/{name}");
            reported.iris.iter().position(|i| *i == iri).expect(name)
        };
        let users = required_by(&internal, &reported);
        let required: BTreeSet<usize> = users.keys().copied().collect();
        assert_eq!(required, ["A", "B", "C", "D"].map(pos).into());
        assert!(users.values().flatten().all(|&user| user == pos("S")));
    }

    /// #792: while the outer classification still owns its pre-check signals,
    /// run a second classification on the same worker. Broadcast forces that
    /// interleaving without depending on which side of a join gets stolen.
    #[test]
    fn reentrant_classify_keeps_consistency_signals() {
        const SRC: &str = "Prefix(:=<http://ex/>) Ontology(
            Declaration(Class(:A)) Declaration(Class(:B)) SubClassOf(:A :B))";
        let pool = rayon::ThreadPoolBuilder::new()
            .num_threads(2)
            .stack_size(32 * 1024 * 1024)
            .build()
            .expect("two workers");
        pool.install(|| {
            let internal = convert_ontology(&parse(SRC)).expect("convert");
            let caller = std::thread::current().id();
            for naive in [false, true] {
                let outer = with_classify_stats(&internal, || {
                    let result =
                        classify_top_down_internal_impl(&internal, None, None, None, None)?;
                    // Model a cut and a trusted, incomplete consistency wedge.
                    // No clock or process-wide configuration is involved.
                    crate::mark_consistency_undetermined();
                    crate::mark_consistency_trusted_wedge();
                    crate::note_consistency_trusted_gaps((2, 3));
                    crate::update_consistency_wedge_report(|r| r.merge_churn_stops = 4);
                    let workers = rayon::broadcast(|_| {
                        if std::thread::current().id() != caller {
                            return false;
                        }
                        let inner = if naive {
                            classify_n2(&parse(SRC))
                        } else {
                            classify(&parse(SRC))
                        }
                        .expect("inner classification");
                        assert!(!inner.stats.consistency_undetermined);
                        assert!(!inner.stats.relies_on_trusted_consistency);
                        assert_eq!(inner.stats.consistency_wedge_clauses_deferred, 0);
                        assert_eq!(inner.stats.consistency_wedge_merge_churn_stops, 0);
                        true
                    });
                    assert_eq!(workers.iter().filter(|&&ran| ran).count(), 1);
                    Ok(result)
                })
                .expect("outer classification");
                assert!(outer.0.stats.consistency_undetermined);
                assert!(outer.0.stats.relies_on_trusted_consistency);
                assert_eq!(outer.0.stats.consistency_wedge_clauses_deferred, 3);
                assert_eq!(outer.0.stats.consistency_wedge_merge_churn_stops, 4);
            }
        });
    }

    // ───────────────────────────────────────────────────────────────────────
    // #446: the consistency probe reports its own give-up, and each admitted
    // call replaces the previous call's outcome.

    /// #437 reproducer B: `TBox` only (so the probe's wedge layer has nothing to
    /// seed and layer 3 decides), inconsistent, four classes unsatisfiable.
    const PROBE_B: &str = "Prefix(:=<http://gen.rustdl/o#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://gen.rustdl/o>
Declaration(Class(:C1)) Declaration(Class(:C2)) Declaration(Class(:C4)) Declaration(Class(:C5))
Declaration(ObjectProperty(:r0)) Declaration(ObjectProperty(:r1))
SubClassOf(ObjectSomeValuesFrom(:r1 owl:Thing) :C4)
DisjointUnion(:C2 :C1 :C4)
SubClassOf(:C5 :C4)
EquivalentClasses(:C5 ObjectAllValuesFrom(:r1 ObjectUnionOf(:C5 :C2)))
SubClassOf(:C2 ObjectSomeValuesFrom(:r0 ObjectHasSelf(ObjectInverseOf(:r1))))
EquivalentClasses(:C1 ObjectSomeValuesFrom(:r0 :C4))
)";

    #[test]
    fn expired_wedge_and_decided_fallback_are_distinct_from_an_undecided_pair() {
        let internal = convert_ontology(&parse(
            "Ontology(
            Declaration(Class(<urn:A>)) Declaration(Class(<urn:B>))
            SubClassOf(<urn:A> <urn:B>))",
        ))
        .expect("convert");
        let reported = ReportedClasses::collect(&internal);
        let prepared = PreparedOntology::from_internal(internal).expect("prepare");
        let (a, b) = (reported.class_id(0), reported.class_id(1));
        let (verdict, _, cut) = prepared.hyper_decide_blind(a, b, Some(Instant::now()));
        assert_eq!(verdict, crate::HyperVerdict::Unknown);
        assert!(cut);
        let (_, _, unbounded_cut) = prepared.hyper_decide_blind(a, b, None);
        assert!(!unbounded_cut);
        let local = ClassificationStats {
            recovered_wedge_timeouts: usize::from(cut),
            ..Default::default()
        };
        let mut stats = ClassificationStats::default();
        fold_probe_stats(&mut stats, local);
        assert_eq!(stats.recovered_wedge_timeouts, 1);
        assert_eq!(stats.timed_out_pairs, 0);
        assert!(stats.timed_out_pair_ids.is_empty());
    }

    #[test]
    fn wedge_recheck_respects_expired_global_even_without_local_limit() {
        let internal =
            owl_dl_core::convert::convert_ontology(&parse("Ontology(Declaration(Class(<urn:A>)))"))
                .expect("convert");
        let id = ReportedClasses::collect(&internal).class_id(0);
        let prepared = PreparedOntology::from_internal(internal).expect("prepare");
        let expired = Some(Instant::now());
        for local in [None, Some(std::time::Duration::from_secs(1))] {
            assert_eq!(
                recheck_class(&prepared, id, expired, local).expect("cut"),
                None
            );
            assert_eq!(
                recheck_class(&prepared, id, None, local).expect("decide"),
                Some(true)
            );
        }
    }

    #[test]
    fn guarded_retry_candidate_still_needs_block_verification() {
        let internal = owl_dl_core::convert::convert_ontology(&parse(
            "Ontology(ClassAssertion(<urn:A> <urn:a>))",
        ))
        .expect("convert");
        let reported = ReportedClasses::collect(&internal);
        for check in [Some(false), None] {
            let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
            let cache = prepared.consistency.as_ref().expect("seeded wedge");
            cache.retry_candidate.set(()).expect("fresh candidate");
            // Force a fresh wedge timeout, and script the #661 recheck.
            prepared
                .block_verify
                .set(check)
                .expect("fresh verification");
            let result = with_classify_stats(&internal, || {
                let mut result =
                    classify_top_down_internal_impl(&internal, None, None, None, None)?;
                let stats = &mut result.stats;
                stats.inconsistent = probe_says_inconsistent(
                    &internal,
                    &prepared,
                    &reported,
                    &HashSet::new(),
                    reported.len(),
                    stats,
                    true,
                    std::time::Duration::ZERO,
                );
                Ok(result)
            })
            .expect("classification");
            let stats = result.0.stats;
            assert!(stats.consistency_probe_admitted);
            assert_eq!(stats.consistency_probe_gave_up, check.is_none());
            assert_eq!(stats.consistency_undetermined, check.is_none());
            assert_eq!(stats.inconsistent, check == Some(false));
            assert_eq!(stats.relies_on_trusted_consistency, check.is_none());
        }
    }

    /// #896: the post-walk probe on an invalid wedge model the main tableau did not decide.
    #[test]
    fn an_invalid_model_leaves_the_consistency_probe_open() {
        use crate::invalid_model_tests::{FORCE_INVALID, NO_RECHECK};
        let internal = owl_dl_core::convert::convert_ontology(&parse(
            "Ontology(ClassAssertion(<urn:A> <urn:a>))",
        ))
        .expect("convert");
        let reported = ReportedClasses::collect(&internal);
        for (invalid, no_recheck) in [(false, false), (true, false), (true, true)] {
            let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
            FORCE_INVALID.set(invalid);
            NO_RECHECK.set(no_recheck);
            let mut stats = ClassificationStats::default();
            let inconsistent = probe_says_inconsistent(
                &internal,
                &prepared,
                &reported,
                &HashSet::new(),
                reported.len(),
                &mut stats,
                true,
                std::time::Duration::from_secs(10),
            );
            FORCE_INVALID.set(false);
            NO_RECHECK.set(false);
            assert!(!inconsistent);
            assert!(stats.consistency_probe_admitted);
            assert_eq!(stats.consistency_probe_gave_up, no_recheck);
        }
    }

    /// #918: the check for reasoning by cases ends at the caller's own limit.
    #[test]
    fn the_case_split_check_ends_at_the_hard_limit() {
        let internal = owl_dl_core::convert::convert_ontology(&parse(
            "Ontology(
            SubClassOf(<urn:C> DataSomeValuesFrom(<urn:d> DataOneOf(\"0\" \"1\")))
            SubClassOf(DataSomeValuesFrom(<urn:d> DataOneOf(\"1\" \"5\")) <urn:U>)
            ClassAssertion(<urn:C> <urn:c>) ClassAssertion(ObjectUnionOf(<urn:V> <urn:W>) <urn:e>))",
        ))
        .expect("convert");
        let reported = ReportedClasses::collect(&internal);
        for past in [false, true] {
            let mut prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
            assert!(prepared.wedge_sat_only_case_split());
            prepared.set_hard_deadline(past.then(std::time::Instant::now));
            crate::mark_consistency_trusted_wedge();
            let mut stats = ClassificationStats::default();
            assert!(!probe_says_inconsistent(
                &internal,
                &prepared,
                &reported,
                &HashSet::new(),
                reported.len(),
                &mut stats,
                false,
                std::time::Duration::from_secs(10),
            ));
            assert!(stats.consistency_probe_admitted && !stats.consistency_probe_gave_up);
            assert_eq!(crate::take_consistency_trusted_wedge(), past);
        }
    }

    #[test]
    fn a_later_probe_outcome_replaces_an_earlier_one() {
        let internal = owl_dl_core::convert::convert_ontology(&parse(PROBE_B)).expect("convert");
        let reported = ReportedClasses::collect(&internal);
        let n = reported.len();
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
        let unsat: HashSet<usize> = [0].into_iter().collect();
        let mut stats = ClassificationStats::default();
        let probe = |stats: &mut ClassificationStats, ms: u64| {
            probe_says_inconsistent(
                &internal,
                &prepared,
                &reported,
                &unsat,
                n,
                stats,
                false,
                std::time::Duration::from_millis(ms),
            )
        };
        // A zero budget cuts layer 3 at once: no verdict, a give-up.
        assert!(!probe(&mut stats, 0));
        assert!(stats.consistency_probe_admitted);
        assert!(stats.consistency_probe_gave_up, "a cut probe gave up");
        // A generous budget finds the clash: the give-up is replaced.
        assert!(probe(&mut stats, 30_000), "B is inconsistent");
        assert!(
            !stats.consistency_probe_gave_up,
            "a verdict replaces the give-up"
        );
        // And back: a later give-up replaces the earlier verdict.
        assert!(!probe(&mut stats, 0));
        assert!(stats.consistency_probe_gave_up);
    }

    /// #466: on a `TBox`-only KB with NO unsat class found, a cut per-class unsat
    /// probe admits the probe (the empty unsat set proves nothing), and a cut
    /// SUBSUMPTION pair alone does not. Before #466 neither admitted, so a
    /// `TBox`-only inconsistent KB whose unsat probes were all cut read
    /// `consistent: true` with `consistency_undetermined: false`.
    #[test]
    fn a_cut_unsat_probe_admits_the_probe_on_a_tbox_only_kb() {
        let internal = owl_dl_core::convert::convert_ontology(&parse(PROBE_B)).expect("convert");
        assert!(!has_abox_axioms(&internal), "the fixture must be TBox-only");
        let reported = ReportedClasses::collect(&internal);
        let n = reported.len();
        let prepared = PreparedOntology::from_internal(internal.clone()).expect("prepare");
        let no_unsat: HashSet<usize> = HashSet::new();
        let probe = |stats: &mut ClassificationStats, ms: u64| {
            probe_says_inconsistent(
                &internal,
                &prepared,
                &reported,
                &no_unsat,
                n,
                stats,
                false,
                std::time::Duration::from_millis(ms),
            )
        };
        // Control: a cut subsumption pair `(0, 1)`, no cut unsat probe. Not admitted.
        let mut stats = ClassificationStats {
            timed_out_pairs: 1,
            timed_out_pair_ids: vec![(0, 1)],
            ..ClassificationStats::default()
        };
        assert!(!probe(&mut stats, 30_000));
        assert!(
            !stats.consistency_probe_admitted,
            "a pair cut must not admit"
        );
        // A cut unsat probe of class 0: admitted. A zero budget gives up (reported
        // as undetermined); a generous one finds B's clash.
        let cut = || ClassificationStats {
            timed_out_pairs: 1,
            cut_unsat_probes: 1,
            timed_out_pair_ids: vec![(0, 0)],
            ..ClassificationStats::default()
        };
        let mut stats = cut();
        assert!(!probe(&mut stats, 0));
        assert!(stats.consistency_probe_admitted, "a cut unsat probe admits");
        assert!(stats.consistency_probe_gave_up);
        let mut stats = cut();
        assert!(probe(&mut stats, 30_000), "B is inconsistent");
        assert!(stats.consistency_probe_admitted);
    }

    // ───────────────────────────────────────────────────────────────────────
    // `RUSTDL_FRAGMENT_BARE_DECL` — bare symmetry / inverse declarations.
    //
    // NEGATIVES FIRST. Admitting a declaration whose role IS read anywhere is
    // the D10 unsound-completeness bug (gate certifies the closure complete
    // while the saturator silently drops the axiom), so most of these tests
    // assert REFUSAL. `saturator_drops_symmetry_so_the_gate_must_refuse` is the
    // "why": it exhibits an entailment the saturator provably misses.
    // ───────────────────────────────────────────────────────────────────────

    /// The saturation fast path is taken iff any of the three gates admits.
    fn gate_admits(src: &str) -> bool {
        let onto = parse(src);
        let internal = convert_ontology(&onto).expect("fixture converts");
        is_pure_el(&internal)
            || saturator_complete_fragment(&internal)
            || tbox_only_saturator_eligible(&internal)
    }

    /// WHY the gate must refuse an *observable* symmetric role: the EL
    /// saturator has no symmetry rule, so on `Symmetric(r)` + `Range(r, E)` +
    /// `A ⊑ ∃r.B` + `Disjoint(A, E)` — where the backward edge `r(y, x)` puts
    /// `x` in `E`, making `A` unsatisfiable — the saturation closure reports
    /// nothing while the tableau correctly reports `A` unsat. Admitting such an
    /// ontology to the fast path would publish the saturator's miss as a
    /// complete answer.
    #[test]
    fn saturator_drops_symmetry_so_the_gate_must_refuse() {
        let src = format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:E))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    ObjectPropertyRange(:r :E)\n\
    DisjointClasses(:A :E)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
)\n"
        );
        let onto = parse(&src);
        // Ground truth from the complete engine.
        assert!(
            !crate::is_class_satisfiable(&onto, "http://rustdl.test/A")
                .expect("satisfiability check"),
            "fixture is wrong: :A must be unsatisfiable via the symmetric back-edge"
        );
        // The saturator misses it — hence the gate must never certify it.
        // Its rules, without the contexts of `RUSTDL_SAT_INVERSE`: these find it, but they are
        // bounded, so the gate cannot rest on them.
        let sat_only = {
            let _env = EnvGuard::set(&[("RUSTDL_SAT_INVERSE", "0")]);
            classify_saturation_only(&onto).expect("saturation-only")
        };
        assert!(
            sat_only.unsatisfiable_classes().is_empty(),
            "saturator unexpectedly derived the symmetry-driven unsat; \
             if it grew a symmetry rule, revisit BareRoleDecls"
        );
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(
            !gate_admits(&src),
            "D10 BUG: gate admitted an ontology whose symmetric role is read by \
             ObjectPropertyRange and an existential"
        );
    }

    /// Role read by an existential concept ⟹ observable ⟹ refuse.
    #[test]
    fn bare_decl_gate_rejects_symmetric_role_used_in_a_concept() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n\
)\n"
        )));
    }

    /// Role read by `ObjectPropertyDomain` ⟹ observable ⟹ refuse (the backward
    /// edge would type the successor into the domain class).
    #[test]
    fn bare_decl_gate_rejects_symmetric_role_with_domain() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    ObjectPropertyDomain(:r :D)\n\
)\n"
        )));
    }

    /// Observability propagates DOWN the property hierarchy: `r ⊑ s` with `s`
    /// read (here by a concept) makes `r`'s edges readable through `s`.
    #[test]
    fn bare_decl_gate_rejects_symmetric_role_below_an_observable_superrole() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    SymmetricObjectProperty(:r)\n\
    SubObjectPropertyOf(:r :s)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:s :B))\n\
)\n"
        )));
    }

    /// A chain PART matches existing edges ⟹ observable ⟹ refuse.
    #[test]
    fn bare_decl_gate_rejects_symmetric_role_used_as_a_chain_part() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:t))\n\
    Declaration(ObjectProperty(:u))\n\
    SymmetricObjectProperty(:r)\n\
    SubObjectPropertyOf(ObjectPropertyChain(:r :t) :u)\n\
)\n"
        )));
    }

    /// An `ABox` edge is read by the `ABox` machinery ⟹ observable ⟹ refuse.
    #[test]
    fn bare_decl_gate_rejects_symmetric_role_with_an_abox_assertion() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(NamedIndividual(:a))\n\
    Declaration(NamedIndividual(:b))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    ObjectPropertyAssertion(:r :a :b)\n\
)\n"
        )));
    }

    /// `InverseObjectProperties(p, q)` needs BOTH sides unread — one used side
    /// makes the equality observable.
    #[test]
    fn bare_decl_gate_rejects_inverse_pair_when_one_side_is_used() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:p))\n\
    Declaration(ObjectProperty(:q))\n\
    InverseObjectProperties(:p :q)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:q :B))\n\
)\n"
        )));
    }

    /// DEFAULT-OFF CONTROL: with the variable UNSET the feature is inert. (The
    /// `=0` control below cannot see a flipped default, so this test is what
    /// pins the default itself.)
    #[test]
    #[allow(unsafe_code)]
    fn fast_direct_subsumers_flag_defaults_on() {
        let _lock = crate::test_env_lock();
        let prev = std::env::var_os("RUSTDL_FAST_DIRECT_SUBSUMERS");
        unsafe { std::env::remove_var("RUSTDL_FAST_DIRECT_SUBSUMERS") };
        let unset = fast_direct_subsumers_enabled();
        unsafe { std::env::set_var("RUSTDL_FAST_DIRECT_SUBSUMERS", "0") };
        let off = fast_direct_subsumers_enabled();
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_FAST_DIRECT_SUBSUMERS", v) },
            None => unsafe { std::env::remove_var("RUSTDL_FAST_DIRECT_SUBSUMERS") },
        }
        assert!(
            unset,
            "RUSTDL_FAST_DIRECT_SUBSUMERS must default ON since 0.4.7"
        );
        assert!(!off, "RUSTDL_FAST_DIRECT_SUBSUMERS=0 must still revert");
    }

    #[test]
    #[allow(unsafe_code)]
    fn bare_decl_flag_defaults_on() {
        let _lock = crate::test_env_lock();
        let prev = std::env::var_os("RUSTDL_FRAGMENT_BARE_DECL");
        unsafe { std::env::remove_var("RUSTDL_FRAGMENT_BARE_DECL") };
        let unset = crate::fragment_bare_decl_enabled();
        unsafe { std::env::set_var("RUSTDL_FRAGMENT_BARE_DECL", "0") };
        let off = crate::fragment_bare_decl_enabled();
        match prev {
            Some(v) => unsafe { std::env::set_var("RUSTDL_FRAGMENT_BARE_DECL", v) },
            None => unsafe { std::env::remove_var("RUSTDL_FRAGMENT_BARE_DECL") },
        }
        // Default flipped ON in 0.4.7. Both halves matter: an UNSET variable must
        // enable, and `=0` must still revert -- a flag whose opt-out silently stopped
        // working would leave no way back to the prior behaviour.
        assert!(
            unset,
            "RUSTDL_FRAGMENT_BARE_DECL must default ON since 0.4.7"
        );
        assert!(!off, "RUSTDL_FRAGMENT_BARE_DECL=0 must still revert");
    }

    /// FLAG-OFF CONTROL: even a provably unread declaration keeps the ontology
    /// off the fast path, i.e. the default path is byte-identical to pre-change.
    #[test]
    fn bare_decl_gate_flag_off_rejects_even_an_unread_symmetric_role() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "0")]);
        assert!(!gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    SubClassOf(:A :B)\n\
)\n"
        )));
    }

    /// POSITIVE: an EL ontology that merely NAMES a symmetric property.
    #[test]
    fn bare_decl_gate_admits_an_unread_symmetric_role() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SymmetricObjectProperty(:r)\n\
    SubClassOf(:A :B)\n\
)\n"
        )));
    }

    /// POSITIVE: both sides of the inverse pair unread.
    #[test]
    fn bare_decl_gate_admits_an_unread_inverse_pair() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:p))\n\
    Declaration(ObjectProperty(:q))\n\
    InverseObjectProperties(:p :q)\n\
    SubClassOf(:A :B)\n\
)\n"
        )));
    }

    /// POSITIVE: the shape that actually occurs in the ORE corpus
    /// (`ore_ont_8470`): the symmetric role is transitive and sits under a
    /// super-role, but nothing in the whole ontology ever reads either role's
    /// edges. `TransitiveRole` is not a read — it only enlarges `r`'s own edge
    /// set — so the whole unread component stays admissible.
    #[test]
    fn bare_decl_gate_admits_unread_symmetric_transitive_under_unread_superrole() {
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "1")]);
        assert!(gate_admits(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    Declaration(ObjectProperty(:used))\n\
    SymmetricObjectProperty(:r)\n\
    TransitiveObjectProperty(:r)\n\
    SubObjectPropertyOf(:r :s)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:used :B))\n\
)\n"
        )));
    }

    /// GATE PROBE for `RUSTDL_FRAGMENT_BARE_DECL` — reports, per ontology, the
    /// saturation-fast-path gate verdict with the flag OFF and ON.
    ///
    /// Exists because *grep is not the gate*: 205 of the 257 known-DNF ORE
    /// ontologies textually contain a `SymmetricObjectProperty` /
    /// `InverseObjectProperties` line, but only a fraction are blocked by
    /// **only** that. Running `classify` to read the `# mode:` banner costs a
    /// full DNF timeout per refused ontology; this probe costs one conversion.
    ///
    /// ```sh
    /// RUSTDL_GATE_PROBE_LIST=/path/to/paths.txt \
    ///   cargo test -p owl-dl-reasoner --release fragment_bare_decl_gate_probe \
    ///   -- --ignored --nocapture
    /// ```
    ///
    /// Prints `<stem> off=<yes|no> on=<yes|no>`; the recovered set is the rows
    /// with `off=no on=yes`.
    #[test]
    #[ignore = "measurement tool; needs RUSTDL_GATE_PROBE_LIST=<file of ontology paths>"]
    fn fragment_bare_decl_gate_probe() {
        let Some(list) = std::env::var_os("RUSTDL_GATE_PROBE_LIST") else {
            eprintln!("SKIP: set RUSTDL_GATE_PROBE_LIST to a file of ontology paths");
            return;
        };
        let listing = std::fs::read_to_string(&list).expect("probe list is readable");
        for line in listing.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let path = std::path::Path::new(line);
            let Ok(src) = std::fs::read_to_string(path) else {
                println!("{line} READ_ERROR");
                continue;
            };
            let mut reader = Cursor::new(src);
            let Ok((onto, _)) = read::<RcStr, _, SetOntology<RcStr>, _>(
                &mut reader,
                ParserConfiguration::default(),
            ) else {
                println!("{line} PARSE_ERROR");
                continue;
            };
            let Ok(internal) = convert_ontology(&onto) else {
                println!("{line} CONVERT_ERROR");
                continue;
            };
            #[allow(unsafe_code)]
            let verdict = |on: bool| {
                // SAFETY: this probe is `#[ignore]`d and run single-threaded on
                // demand; no other thread reads the environment concurrently.
                unsafe {
                    if on {
                        std::env::set_var("RUSTDL_FRAGMENT_BARE_DECL", "1");
                    } else {
                        std::env::remove_var("RUSTDL_FRAGMENT_BARE_DECL");
                    }
                }
                is_pure_el(&internal)
                    || saturator_complete_fragment(&internal)
                    || tbox_only_saturator_eligible(&internal)
            };
            let off = verdict(false);
            let on = verdict(true);
            println!(
                "{line} off={} on={}",
                if off { "yes" } else { "no" },
                if on { "yes" } else { "no" }
            );
        }
    }

    /// Diagnostic probe, first written for wine's residual-31 cluster A (why classify
    /// missed `food#Fruit ⊑ food#EdibleThing`; closed). It compares the fresh
    /// `is_subclass_of` and the wedge against the classify-path ABox-seeded
    /// `PreparedOntology::decide_with_deadline` at 5 s. See
    /// `docs/wine-residual-31-diagnosis-2026-06-07.md`. `#[ignore]`d (needs the
    /// gitignored wine fixture); run with `-- --ignored --nocapture`.
    ///
    /// It pins two things:
    /// - the Fruit probe is decided: since bc6ef93e by an SP-B2c axiom, not by a
    ///   faster search;
    /// - a satisfiable probe, `Wine ⊓ ¬RedWine`, still gets no verdict from the
    ///   ABox-seeded search, while the same probe without the `ABox` answers at once
    ///   (the control that ties the pin to the seed).
    #[test]
    #[ignore = "needs ontologies/real/wine.ofn; pins the ABox-seeded prepared.decide pathology on wine"]
    fn wine_fruit_prepared_vs_fresh_probe() {
        use horned_owl::io::ofn::reader::read as read_ofn;
        let path = std::path::Path::new("../../ontologies/real/wine.ofn");
        assert!(
            path.exists(),
            "missing {} (run ./scripts/fetch-real-ontologies.sh)",
            path.display()
        );
        let f = "http://www.w3.org/TR/2003/PR-owl-guide-20031209/food#Fruit";
        let e = "http://www.w3.org/TR/2003/PR-owl-guide-20031209/food#EdibleThing";
        let src = std::fs::read_to_string(path).expect("read wine");
        let parse_onto = || {
            let mut r = Cursor::new(src.clone());
            let (o, _): (SetOntology<RcStr>, _) =
                read_ofn(&mut r, ParserConfiguration::default()).expect("parse wine");
            o
        };

        // Fresh path (what subclass / explain use).
        let fresh = crate::is_subclass_of(&parse_onto(), f, e).expect("fresh is_subclass_of");
        eprintln!("FRESH is_subclass_of(Fruit, EdibleThing) = {fresh}");

        // Classify-path: PreparedOntology::decide_raw on `Fruit ⊓ ¬EdibleThing`.
        let internal = owl_dl_core::convert::convert_ontology(&parse_onto()).expect("convert");
        let cons = "http://www.w3.org/TR/2003/PR-owl-guide-20031209/food#ConsumableThing";
        let fid = internal.vocabulary.class_id(f).expect("Fruit id");
        let eid = internal.vocabulary.class_id(e).expect("EdibleThing id");
        let cid = internal
            .vocabulary
            .class_id(cons)
            .expect("ConsumableThing id");
        let wine_ns = "http://www.w3.org/TR/2003/PR-owl-guide-20031209/wine#";
        let wid = internal
            .vocabulary
            .class_id(&format!("{wine_ns}Wine"))
            .expect("Wine id");
        let rid = internal
            .vocabulary
            .class_id(&format!("{wine_ns}RedWine"))
            .expect("RedWine id");
        // EL closure witness?
        let closure = owl_dl_saturation::saturate(&internal);
        eprintln!(
            "CLOSURE.contains(Fruit, EdibleThing) = {}",
            closure.contains(fid, eid)
        );
        let prepared = PreparedOntology::from_internal(internal).expect("prepare");
        // The classify walk tries the WEDGE first (hyper_decide), only falling
        // to the tableau on a non-proof. Measure both deadlines.
        let tw = std::time::Instant::now();
        let wedge_unbounded = prepared.hyper_decide(fid, eid, None);
        eprintln!(
            "WEDGE prepared.hyper_decide(None) = {wedge_unbounded:?} in {} ms",
            tw.elapsed().as_millis()
        );
        let tw2 = std::time::Instant::now();
        let wdl = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let wedge_200 = prepared.hyper_decide(fid, eid, Some(wdl));
        eprintln!(
            "WEDGE prepared.hyper_decide(Fruit,EdibleThing,200ms) = {wedge_200:?} in {} ms",
            tw2.elapsed().as_millis()
        );
        // The descent GATE: EdibleThing ⊑ ConsumableThing (top-level), so the
        // walk reaches EdibleThing only by first accepting ConsumableThing.
        let tc = std::time::Instant::now();
        let cdl = std::time::Instant::now() + std::time::Duration::from_millis(200);
        let wedge_cons = prepared.hyper_decide(fid, cid, Some(cdl));
        eprintln!(
            "WEDGE prepared.hyper_decide(Fruit,ConsumableThing,200ms) = {wedge_cons:?} in {} ms  [descent gate]",
            tc.elapsed().as_millis()
        );
        // SEPARATE finding (NOT cluster A's cause — the WEDGE proves Fruit ⊑
        // EdibleThing in 0 ms above, so the tableau is never reached for this
        // pair in classify). The ABox/nominal-seeded `prepared.decide` is
        // pathologically slow: every probe re-completes wine's ~206-individual
        // ABox. Cluster A's actual cause is the defined-sup sweep coverage gap; see
        // docs/classify-recovery-scope-2026-06-07.md.
        //
        // Since bc6ef93e (SP-B2c, 2026-06-23) this pair no longer shows it: the
        // core pass adds `Fruit ⊑ EdibleThing` as an axiom (`Fruit ≡ ⊔Dᵢ`, every
        // `Dᵢ ⊑ EdibleThing`), and the probe answers `Some(false)` in milliseconds.
        // The pathology itself is NOT fixed: the satisfiable probe below still
        // reaches it, and pins it.
        //
        // A deadline-bounded probe can also end `Err(NoVerdict)` (the search
        // bottomed out with early abandon off); both read as "no verdict" here.
        let no_verdict = |r: Result<Option<bool>, crate::ReasonError>| match r {
            Ok(v) => v,
            Err(crate::ReasonError::NoVerdict) => None,
            Err(e) => panic!("prepared.decide_with_deadline: {e:?}"),
        };
        let build = |pool: &mut owl_dl_core::ir::ConceptPool| {
            let fc = pool.atomic(fid);
            let ec = pool.atomic(eid);
            let nec = pool.not(ec);
            pool.and(vec![fc, nec])
        };
        let t0 = std::time::Instant::now();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let bounded = no_verdict(prepared.decide_with_deadline(deadline, build));
        let ms = t0.elapsed().as_millis();
        eprintln!(
            "PREPARED.decide_with_deadline(5s) = {bounded:?} in {ms} ms (depth_capped={})",
            crate::last_probe_depth_capped()
        );

        eprintln!(
            "VERDICT: {}",
            match (fresh, bounded) {
                (true, None) =>
                    "prepared cannot prove Fruit ⊑ EdibleThing in 5s: the pre-SP-B2c state \
                     (before bc6ef93e), or the SP-B2c axiom is gone",
                (true, Some(false)) =>
                    "prepared agrees (subsumed): the SP-B2c axiom (bc6ef93e) closes the probe \
                     before the ABox-seeded search; the satisfiable probe below shows the latter",
                (true, Some(true)) =>
                    "prepared returns WRONG Sat ⇒ PreparedOntology completeness bug",
                _ => "fresh disagrees — re-examine",
            }
        );
        assert!(fresh, "fresh is_subclass_of must prove Fruit ⊑ EdibleThing");
        assert_eq!(
            bounded,
            Some(false),
            "prepared.decide no longer proves Fruit ⊑ EdibleThing within 5 s: \
             the SP-B2c common-subsumer axiom (bc6ef93e) is gone or no longer reaches \
             the tableau"
        );

        // The pathology pin, on a pair that still reaches it. `Wine ⊓ ¬RedWine` is
        // satisfiable (the oracle has only RedWine ⊑ Wine), so the search must
        // complete the seeded ABox to answer. On 3f85ee41 it gives no verdict: early
        // abandon cuts it on the depth cap in ~1.5 s (`RUSTDL_TABLEAU_EARLY_ABANDON=0`:
        // the 5 s deadline, as on b8ef6d9c, before SP-B2c). See also
        // docs/known-limitations/bounded-probe-depth-cap.md (#288).
        let wine_not_red = |pool: &mut owl_dl_core::ir::ConceptPool| {
            let w = pool.atomic(wid);
            let r = pool.atomic(rid);
            let nr = pool.not(r);
            pool.and(vec![w, nr])
        };
        // The control: the same probe and the same TBox, without the ABox seed. It
        // must answer `Some(true)` at once; that ties the pin's `None` to the seed,
        // not to the query.
        let t2 = std::time::Instant::now();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let unseeded = no_verdict(crate::decide(
            &prepared.pool,
            &prepared.tbox,
            &prepared.hierarchy,
            &prepared.inverse_pairs,
            &prepared.chain_axioms,
            &prepared.asymmetric_roles,
            &prepared.disjoint_role_pairs,
            &prepared.complements,
            &crate::Abox::default(),
            &[],
            &[],
            &prepared.dkey_ranges,
            &prepared.tableau_id,
            &prepared.blocking_profile,
            Some(deadline),
            wine_not_red,
        ));
        eprintln!(
            "UNSEEDED decide(Wine ⊓ ¬RedWine, no ABox, 5s) = {unseeded:?} in {} ms",
            t2.elapsed().as_millis()
        );
        assert_eq!(
            unseeded,
            Some(true),
            "control: without the ABox seed Wine ⊓ ¬RedWine must be satisfiable within 5 s"
        );

        let t1 = std::time::Instant::now();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        let sat_probe = no_verdict(prepared.decide_with_deadline(deadline, wine_not_red));
        let depth_capped = crate::last_probe_depth_capped();
        eprintln!(
            "PREPARED.decide_with_deadline(Wine ⊓ ¬RedWine, 5s) = {sat_probe:?} in {} ms \
             (depth_capped={depth_capped})",
            t1.elapsed().as_millis(),
        );
        assert_ne!(
            sat_probe,
            Some(false),
            "WRONG: prepared.decide calls Wine ⊓ ¬RedWine unsatisfiable (Wine ⋢ RedWine)"
        );
        assert_eq!(
            sat_probe, None,
            "prepared.decide now answers a satisfiable wine probe within 5 s: the \
             ABox-seeding pathology may be fixed; update \
             docs/wine-residual-31-diagnosis-2026-06-07.md and \
             docs/classify-recovery-scope-2026-06-07.md §2"
        );
        if crate::tableau_early_abandon_enabled() {
            assert!(
                depth_capped,
                "the pin's no-verdict is no longer the early-abandon depth-cap cut; \
                 re-measure before reading it as the same pathology"
            );
        }
    }

    const HEADER: &str = "\
Prefix(:=<http://rustdl.test/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n";

    /// #539: `classify_saturation_only` marks consistency undetermined off `PureEl`,
    /// but never next to a proved inconsistency, and never on `PureEl`.
    #[test]
    fn saturation_only_consistency_undetermined_raw_stat() {
        let run = |body: &str| {
            let onto = parse(&format!(
                "{HEADER}Ontology(<http://rustdl.test/test>\n{body}\n)\n"
            ));
            let h = classify_saturation_only(&onto).expect("saturation-only");
            (h.stats.inconsistent, h.stats.consistency_undetermined)
        };
        // PureEl: the saturator decides.
        assert_eq!(
            run("Declaration(Class(:C)) SubClassOf(:C :D)"),
            (false, false)
        );
        // Not PureEl, no clash found: undetermined.
        assert_eq!(
            run("Declaration(Class(:C)) SubClassOf(:C ObjectUnionOf(:D :E))"),
            (false, true)
        );
        // Not PureEl, the closure proves the clash (`⊤ ⊑ D ⊑ ⊥`): inconsistent only.
        assert_eq!(
            run("SubClassOf(owl:Thing :D) SubClassOf(:D owl:Nothing) \
                 SubClassOf(:C ObjectUnionOf(:D :E))"),
            (true, false)
        );
    }

    /// Test-only RAII env-var guard. Sets each `(key, val)` on
    /// construction and restores the prior values (or removes them) on
    /// drop. Used to pin the orchestrator flags a test was written
    /// against — notably `RUSTDL_HORN_SHORTCIRCUIT` (Phase 2b) and
    /// `RUSTDL_SNAPSHOT_CAPTURE` (Phase 1c), both of which flipped to
    /// default-ON after several of these tests were written and otherwise
    /// bypass the per-pair loop / `pure_el_mode` path under test.
    ///
    /// The orchestrator reads these vars from the process-global
    /// environment, so the guard also holds a module-wide mutex for its
    /// whole lifetime: any test that pins a flag — or classifies a
    /// Horn-but-non-EL ontology whose verdict depends on one — must build
    /// exactly one guard and hold it for the whole test body, so such
    /// tests never run concurrently and never observe each other's
    /// transient values. One guard per test (not nested): each guard
    /// takes the lock once. The mutex is poison-tolerant so a panicking
    /// test doesn't cascade-fail the rest.
    #[allow(unsafe_code)]
    struct EnvGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        prev: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl EnvGuard {
        #[allow(unsafe_code)]
        fn set(vars: &[(&'static str, &str)]) -> Self {
            let lock = crate::test_env_lock();
            let mut prev = Vec::with_capacity(vars.len());
            for &(k, v) in vars {
                prev.push((k, std::env::var_os(k)));
                unsafe { std::env::set_var(k, v) };
            }
            Self { _lock: lock, prev }
        }
    }

    impl Drop for EnvGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            for (k, v) in &self.prev {
                match v {
                    Some(val) => unsafe { std::env::set_var(k, val) },
                    None => unsafe { std::env::remove_var(k) },
                }
            }
        }
    }

    #[test]
    fn classify_picks_up_explicit_chain() {
        // A ⊑ B ⊑ C — classification should yield both direct edges.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        assert!(h.is_subclass(&iri("A"), &iri("B")));
        assert!(h.is_subclass(&iri("B"), &iri("C")));
        assert!(h.is_subclass(&iri("A"), &iri("C")));
        assert!(!h.is_subclass(&iri("C"), &iri("A")));
        let direct = h.direct_subsumers(&iri("A"));
        assert_eq!(direct, vec![iri("B")]);
    }

    const ORIGINS: [crate::LabelOrigin; 3] = [
        crate::LabelOrigin::Wedge,
        crate::LabelOrigin::ProvenRow,
        crate::LabelOrigin::MainTableau,
    ];

    /// The sweep index and the marked tier walk must select and count exactly what testing
    /// every class one by one would, on random hierarchies and label sets.
    #[test]
    fn filtered_candidate_lists_match_testing_every_class() {
        const N: usize = 14;
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move |m: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            usize::try_from(state % m as u64).expect("small")
        };
        let (mut probed, mut pruned_total) = (0, 0);
        for _ in 0..30 {
            // Told edges only run from a higher to a lower number, so 0..N is a valid
            // placement order.
            let mut body = String::new();
            for i in 0..N {
                writeln!(body, "Declaration(Class(:C{i}))").expect("write");
                for j in (0..i).filter(|_| next(6) == 0).collect::<Vec<_>>() {
                    writeln!(body, "SubClassOf(:C{i} :C{j})").expect("write");
                }
            }
            let onto = parse(&format!(
                "{HEADER}Ontology(<http://rustdl.test/test>\n{body})\n"
            ));
            let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
            let closure = owl_dl_saturation::saturate(&internal);
            let reported = ReportedClasses::collect(&internal);
            let at: Vec<usize> = (0..N)
                .map(|i| {
                    let iri = format!("http://rustdl.test/C{i}");
                    let id = internal.vocabulary.class_id(&iri).expect("declared");
                    reported.report_pos(id).expect("reported")
                })
                .collect();
            let prepared = PreparedOntology::from_internal(internal).expect("prepare");
            let label_cache: Vec<crate::LabelOracle> = (0..N)
                .map(|_| {
                    if next(5) == 0 {
                        return crate::LabelOracle::NoVerdict;
                    }
                    crate::LabelOracle::Sat {
                        labels: (0..N)
                            .filter(|_| next(4) == 0)
                            .map(|j| reported.class_id(j))
                            .collect(),
                        derived_sups: Vec::new(),
                        abox_blind: false,
                        block_flagged: false,
                        origin: ORIGINS[next(3)],
                    }
                })
                .collect();
            let is_from = |i: usize, from: crate::LabelOrigin| matches!(label_cache[i], crate::LabelOracle::Sat { origin, .. } if origin == from);
            let in_closure =
                |i: usize, j: usize| closure.contains(reported.class_id(i), reported.class_id(j));
            let labels_lack = |i: usize, j: usize| {
                matches!(&label_cache[i], crate::LabelOracle::Sat { labels, .. }
                    if !labels.contains(&reported.class_id(j)))
            };

            // The tier walk, one class at a time.
            let mut supers = vec![Vec::new(); N];
            let mut children = vec![Vec::new(); N];
            let (mut top_level, mut top_pos) = (Vec::new(), vec![NOT_TOP_LEVEL; N]);
            for &c in &at {
                let (mut want, mut want_pruned) = (HashSet::new(), 0);
                let mut seen: HashSet<usize> = HashSet::new();
                let mut frontier: Vec<usize> = top_level.clone();
                while let Some(d) = frontier.pop() {
                    if !seen.insert(d) {
                        continue;
                    }
                    // No probe can hold here: every entailment is in the closure.
                    if in_closure(c, d) {
                        want.insert(d);
                        frontier.extend(&children[d]);
                    } else if labels_lack(c, d) {
                        want_pruned += 1;
                    }
                }
                want = want
                    .iter()
                    .copied()
                    .filter(|&d| !want.iter().any(|&e| e != d && in_closure(e, d)))
                    .collect();
                let mut stats = ClassificationStats::default();
                let parents = find_direct_parents_top_down(
                    c,
                    &reported,
                    &closure,
                    &prepared,
                    &supers,
                    &children,
                    &top_level,
                    &top_pos,
                    None,
                    None,
                    &label_cache,
                    &HashSet::new(),
                    false,
                    &mut stats,
                )
                .expect("walk");
                assert_eq!(parents.iter().copied().collect::<HashSet<_>>(), want);
                let counts = ORIGINS.map(|o| *stats.prunes_of(o));
                let want_counts = ORIGINS.map(|o| if is_from(c, o) { want_pruned } else { 0 });
                assert_eq!(counts, want_counts);
                let trusted = if is_from(c, crate::LabelOrigin::Wedge) {
                    want_pruned
                } else {
                    0
                };
                assert_eq!(
                    stats.trusted_sat_refutations() - stats.hyper_refuted_pairs,
                    trusted
                );
                pruned_total += want_pruned;
                probed += stats.label_cache_pass_through + stats.label_cache_misses;
                for &p in &parents {
                    children[p].push(c);
                }
                if parents.is_empty() {
                    top_pos[c] = u32::try_from(top_level.len()).expect("small");
                    top_level.push(c);
                }
                supers[c] = parents;
            }

            // The sweep, with some classes empty and some already known below the sup.
            let unsat: HashSet<usize> = (0..N).filter(|_| next(8) == 0).collect();
            let sups: Vec<usize> = (0..N)
                .rev()
                .filter(|i| !unsat.contains(i) && next(2) == 0)
                .collect();
            let index = SweepIndex::build(&sups, &reported, &closure, &label_cache, &unsat);
            for &sup in &sups {
                let mut known: Vec<u32> = (0..N).map(|_| u32::from(next(6) == 0) * 7).collect();
                known[sup] = 7;
                let open: Vec<usize> = (0..N)
                    .filter(|&i| known[i] != 7 && !unsat.contains(&i) && !in_closure(i, sup))
                    .collect();
                let (pruned, want): (Vec<usize>, Vec<usize>) =
                    open.into_iter().partition(|&i| labels_lack(i, sup));
                let (candidates, counted) = index.candidates(sup, &mut known, 7);
                assert_eq!(candidates, want);
                assert_eq!(
                    [counted.wedge, counted.proven, counted.tableau],
                    ORIGINS.map(|o| pruned.iter().filter(|&&i| is_from(i, o)).count())
                );
            }
        }
        assert!(probed > 0 && pruned_total > 0, "both outcomes must occur");
    }

    /// Task 3 (label-cache back-fold): `inject_backfold_derived_sups` unit
    /// tests. The classify()-level integration fixtures in
    /// `tests/backfold.rs` exercise the flag end-to-end, but — per that
    /// file's doc comment — the two minimal galen-residual repros
    /// (told-filler / merge-derived-filler) are ALREADY closed by the
    /// ordinary label-cache/hierarchy machinery before back-fold ever runs
    /// (confirmed empirically; also see
    /// `docs/known-limitations/galen-defined-class-monotonicity-residual.md`'s
    /// "Follow-up diagnosis" — there is no small OFN fixture that
    /// reproduces the real galen-scale gap). So the injection function
    /// itself is unit-tested directly here, with a hand-built
    /// `label_cache` whose `derived_sups` is the ONLY channel carrying the
    /// edge — this is what actually exercises the new code.
    #[test]
    fn inject_backfold_derived_sups_adds_entailed_edge() {
        let _env = EnvGuard::set(&[("RUSTDL_CLASSIFY_BACKFOLD", "1")]);
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:C))\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let closure = owl_dl_saturation::saturate(&internal);
        // Declarations only, no DKeys: report position == class id here, which
        // is exactly why these unit tests can index by `id.index()`.
        let reported = ReportedClasses::collect(&internal);
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        let a = internal.vocabulary.class_id(&iri("A")).expect("A id");
        let c = internal.vocabulary.class_id(&iri("C")).expect("C id");
        // No axioms relate A and C — the EL closure does not carry this
        // edge, so `derived_sups` is the only source.
        assert!(!closure.contains(a, c));
        let n = [a, c]
            .iter()
            .map(|id| id.index() as usize + 1)
            .max()
            .expect("non-empty array");
        let mut direct_supers: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut direct_children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut label_cache: Vec<crate::LabelOracle> = vec![crate::LabelOracle::NoVerdict; n];
        label_cache[a.index() as usize] = crate::LabelOracle::Sat {
            labels: std::collections::HashSet::new(),
            derived_sups: vec![c],
            abox_blind: false,
            block_flagged: false,
            origin: crate::LabelOrigin::Wedge,
        };
        let mut stats = ClassificationStats::default();
        inject_backfold_derived_sups(
            &label_cache,
            &closure,
            &reported,
            &mut direct_supers,
            &mut direct_children,
            &mut stats,
        );
        assert_eq!(stats.backfold_recovered, 1);
        assert!(direct_supers[a.index() as usize].contains(&(c.index() as usize)));
        assert!(direct_children[c.index() as usize].contains(&(a.index() as usize)));

        // Rerunning must not double-count or double-push (the dedup guard
        // is `!direct_supers[c].contains(&d)`, checked fresh each call).
        inject_backfold_derived_sups(
            &label_cache,
            &closure,
            &reported,
            &mut direct_supers,
            &mut direct_children,
            &mut stats,
        );
        assert_eq!(
            stats.backfold_recovered, 1,
            "dedup guard must prevent double-counting on rerun"
        );
        assert_eq!(
            direct_supers[a.index() as usize]
                .iter()
                .filter(|&&x| x == c.index() as usize)
                .count(),
            1
        );
    }

    #[test]
    fn inject_backfold_derived_sups_noop_when_flag_off() {
        let _env = EnvGuard::set(&[("RUSTDL_CLASSIFY_BACKFOLD", "0")]);
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:C))\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let closure = owl_dl_saturation::saturate(&internal);
        // Declarations only, no DKeys: report position == class id here, which
        // is exactly why these unit tests can index by `id.index()`.
        let reported = ReportedClasses::collect(&internal);
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        let a = internal.vocabulary.class_id(&iri("A")).expect("A id");
        let c = internal.vocabulary.class_id(&iri("C")).expect("C id");
        let n = [a, c]
            .iter()
            .map(|id| id.index() as usize + 1)
            .max()
            .expect("non-empty array");
        let mut direct_supers: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut direct_children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut label_cache: Vec<crate::LabelOracle> = vec![crate::LabelOracle::NoVerdict; n];
        // Even though `derived_sups` carries the edge, the flag is off, so
        // this must be a complete no-op — byte-identical to pre-Task-3.
        label_cache[a.index() as usize] = crate::LabelOracle::Sat {
            labels: std::collections::HashSet::new(),
            derived_sups: vec![c],
            abox_blind: false,
            block_flagged: false,
            origin: crate::LabelOrigin::Wedge,
        };
        let mut stats = ClassificationStats::default();
        inject_backfold_derived_sups(
            &label_cache,
            &closure,
            &reported,
            &mut direct_supers,
            &mut direct_children,
            &mut stats,
        );
        assert_eq!(stats.backfold_recovered, 0, "flag off ⇒ zero injections");
        assert!(direct_supers[a.index() as usize].is_empty());
        assert!(direct_children[c.index() as usize].is_empty());
    }

    #[test]
    fn inject_backfold_derived_sups_skips_pair_already_in_closure() {
        let _env = EnvGuard::set(&[("RUSTDL_CLASSIFY_BACKFOLD", "1")]);
        // A ⊑ C is ALREADY an EL-closure fact (asserted `SubClassOf`) — the
        // dedup guard (`closure.contains`) must keep this a no-op; the
        // closure seed already carries the edge into the entailment matrix.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :C)\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let closure = owl_dl_saturation::saturate(&internal);
        // Declarations only, no DKeys: report position == class id here, which
        // is exactly why these unit tests can index by `id.index()`.
        let reported = ReportedClasses::collect(&internal);
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        let a = internal.vocabulary.class_id(&iri("A")).expect("A id");
        let c = internal.vocabulary.class_id(&iri("C")).expect("C id");
        assert!(
            closure.contains(a, c),
            "SubClassOf(:A :C) must be an EL-closure fact"
        );
        let n = [a, c]
            .iter()
            .map(|id| id.index() as usize + 1)
            .max()
            .expect("non-empty array");
        let mut direct_supers: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut direct_children: Vec<Vec<usize>> = vec![Vec::new(); n];
        let mut label_cache: Vec<crate::LabelOracle> = vec![crate::LabelOracle::NoVerdict; n];
        label_cache[a.index() as usize] = crate::LabelOracle::Sat {
            labels: std::collections::HashSet::new(),
            derived_sups: vec![c],
            abox_blind: false,
            block_flagged: false,
            origin: crate::LabelOrigin::Wedge,
        };
        let mut stats = ClassificationStats::default();
        inject_backfold_derived_sups(
            &label_cache,
            &closure,
            &reported,
            &mut direct_supers,
            &mut direct_children,
            &mut stats,
        );
        assert_eq!(stats.backfold_recovered, 0);
        assert!(direct_supers[a.index() as usize].is_empty());
    }

    /// An empty member of a defined union does not count in the sweep, whatever the closure
    /// records above it, and a union of empty members is empty, also one level up.
    #[test]
    fn defined_union_sweep_leaves_empty_members_out() {
        let internal = internal_of(
            "    Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
    Declaration(Class(:D)) Declaration(Class(:X)) Declaration(Class(:Y))\n\
    EquivalentClasses(:D ObjectUnionOf(:C :B))\n\
    EquivalentClasses(:C ObjectUnionOf(:A :B))\n\
    SubClassOf(:A :X)\n\
    SubClassOf(:B :Y)\n",
        );
        let closure = owl_dl_saturation::saturate(&internal);
        let reported = ReportedClasses::collect(&internal);
        let len = reported.iris().len();
        let at = |name: &str| {
            let suffix = |iri: &String| iri.ends_with(&format!("/{name}"));
            reported.iris().iter().position(suffix).expect(name)
        };
        let [a, b, c, outer, over_a, over_b] = ["A", "B", "C", "D", "X", "Y"].map(at);
        // The empty classes given, the ones after the sweep, and the superclasses of `C`.
        for (given, after, above_c) in [
            (vec![], vec![], vec![]),
            (vec![b], vec![b], vec![over_a]),
            (vec![a], vec![a], vec![over_b]),
            (vec![a, b], vec![a, b, c, outer], vec![]),
        ] {
            let mut unsat: HashSet<usize> = given.iter().copied().collect();
            let mut supers = vec![Vec::new(); len];
            let mut children = vec![Vec::new(); len];
            let mut stats = ClassificationStats::default();
            let found = sweep_defined_unions(
                &internal,
                &reported,
                &closure,
                &mut unsat,
                &mut supers,
                &mut children,
                &mut stats,
            );
            assert_eq!(unsat, after.iter().copied().collect(), "{given:?}");
            assert_eq!(found, after.len() > given.len(), "{given:?}");
            let named: Vec<usize> = supers[c]
                .iter()
                .copied()
                .filter(|&s| s == over_a || s == over_b)
                .collect();
            assert_eq!(named, above_c, "{given:?}");
        }
    }

    /// Regression for the defined-SUB sweep (cluster A; wine residual-31,
    /// 2026-06-07). A union/covering-defined sub `C ≡ A ⊔ B` ⊑ a PRIMITIVE sup
    /// `X` (every disjunct `⊑ X`) is missed by both the tier-walk (the covering
    /// subsumption isn't in the EL closure) and the defined-sup sweep (`X` is
    /// primitive). The companion defined-SUB sweep recovers it soundly by
    /// construction. Mirrors wine's `Fruit ≡ NonSweetFruit ⊔ SweetFruit ⊑
    /// EdibleThing`. See docs/classify-recovery-scope-2026-06-07.md.
    #[test]
    fn defined_union_sub_under_primitive_sup() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:X))\n\
    EquivalentClasses(:C ObjectUnionOf(:A :B))\n\
    SubClassOf(:A :X)\n\
    SubClassOf(:B :X)\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        // C ≡ A ⊔ B, A ⊑ X, B ⊑ X ⟹ C ⊑ X (every model element of C is in
        // A or B, both ⊑ X). `X` is primitive, so only the defined-SUB sweep
        // recovers this.
        assert!(
            h.is_subclass(&iri("C"), &iri("X")),
            "defined-SUB sweep must place C ⊑ X"
        );
        // Disjuncts and the union are mutually subsumed by X but not vice versa.
        assert!(h.is_subclass(&iri("A"), &iri("X")));
        assert!(!h.is_subclass(&iri("X"), &iri("C")));
    }

    #[test]
    fn classify_groups_equivalents() {
        // EquivalentClasses(A, B) — they should appear as each
        // other's equivalents.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    EquivalentClasses(:A :B)\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        let iri_a = "http://rustdl.test/A".to_string();
        let iri_b = "http://rustdl.test/B".to_string();
        let equiv_a: Vec<String> = h
            .equivalent_classes(&iri_a)
            .into_iter()
            .map(str::to_owned)
            .collect();
        assert!(equiv_a.contains(&iri_a));
        assert!(equiv_a.contains(&iri_b));
    }

    #[test]
    fn classify_flags_unsatisfiable() {
        // Pin the per-pair path: the Horn-shortcircuit fast path
        // (default ON) routes this Horn input to the EL saturation
        // closure, which drops the ¬B clash and misses A ⊑ ⊥.
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // A ⊑ B ⊓ ¬B — A is empty, equivalent to ⊥.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A ObjectIntersectionOf(:B ObjectComplementOf(:B)))\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        assert!(h.unsatisfiable_classes().contains(&"http://rustdl.test/A"));
    }

    #[test]
    fn classify_stats_show_saturation_carries_pure_el() {
        // Pure EL: A ⊑ B ⊑ C ⊑ D. Saturation should handle every
        // (non-reflexive, non-self) pairwise subsumption query
        // without dispatching to the tableau.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
    SubClassOf(:C :D)\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        let stats = h.stats();
        // Pure EL ⇒ tableau is never invoked, saturation alone is
        // both sound and complete here.
        assert!(stats.pure_el_mode);
        assert_eq!(stats.tableau_subsumption_calls, 0);
        assert_eq!(stats.tableau_unsat_calls, 0);
        // Entailed pairs are A⊑B, A⊑C, A⊑D, B⊑C, B⊑D, C⊑D = 6.
        assert_eq!(stats.saturation_subsumption_hits, 6);
    }

    #[test]
    fn classify_with_timeout_matches_untimed_for_simple_input() {
        // A → B → C (pure EL) — even with a tiny timeout, all pairs
        // get answered by saturation (the closure path bypasses the
        // tableau entirely) so the timed and untimed runs agree.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let baseline = classify(&onto).expect("baseline");
        let timed = super::classify_with_timeout(&onto, std::time::Duration::from_millis(50))
            .expect("timed classification");
        assert_eq!(baseline.stats().timed_out_pairs, 0);
        assert_eq!(timed.stats().timed_out_pairs, 0);
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        assert!(timed.is_subclass(&iri("A"), &iri("C")));
        assert_eq!(
            baseline.unsatisfiable_classes(),
            timed.unsatisfiable_classes()
        );
    }

    #[test]
    fn classify_drops_to_tableau_when_axioms_leave_el() {
        // This test exercises the drop-to-tableau path, which the Horn
        // shortcircuit (default ON) bypasses for Horn-but-non-EL inputs.
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // The DisjointObjectProperties axiom is outside our EL
        // saturation fragment — classify should NOT take the pure-EL
        // fast path; it takes the hybrid path and still produces the
        // correct hierarchy. (Pre-2026-06-10 this asserted a tableau
        // call count > 0; the unsat-probe-via-label-cache optimization
        // now decides the trivially-satisfiable classes via the wedge
        // without a main-tableau call, so the documented intent is the
        // fragment routing + verdict correctness, not the call count.)
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        let h = classify(&onto).expect("classification");
        assert!(
            !h.stats().pure_el_mode,
            "non-EL fragment must not take the pure-EL path"
        );
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        assert!(
            h.is_subclass(&iri("A"), &iri("B")),
            "A ⊑ B in the hybrid path"
        );
        assert!(!h.is_subclass(&iri("B"), &iri("A")), "B ⋢ A");
    }

    #[test]
    fn stats_carry_selective_verify_counters_by_default() {
        let s = ClassificationStats::default();
        assert_eq!(s.hyper_refuted_fast_pairs, 0);
        assert_eq!(s.hyper_refuted_fast_flipped_pairs, 0);
    }

    /// Helper for the top-down ↔ naive cross-check: compare the
    /// entailment matrix and unsat set under both classifiers. We
    /// don't compare `ClassificationStats` — the call-count breakdown
    /// is expected to differ by construction.
    fn assert_top_down_matches_naive(onto: &SetOntology<RcStr>) {
        // Compares the naive vs top-down *walk* strategies, both bypassed
        // by the Horn shortcircuit. Callers pin RUSTDL_HORN_SHORTCIRCUIT=0
        // and hold the EnvGuard lock; this helper stays lock-free so it
        // doesn't re-enter the (non-reentrant) mutex.
        let naive = classify_n2(onto).expect("naive classify");
        let td = classify_top_down(onto).expect("top-down classify");
        assert_eq!(
            naive.classes(),
            td.classes(),
            "class list disagrees: naive {:?} vs top-down {:?}",
            naive.classes(),
            td.classes(),
        );
        let unsat_naive: std::collections::BTreeSet<&str> =
            naive.unsatisfiable_classes().into_iter().collect();
        let unsat_td: std::collections::BTreeSet<&str> =
            td.unsatisfiable_classes().into_iter().collect();
        assert_eq!(unsat_naive, unsat_td, "unsat set disagrees");
        for sub in naive.classes() {
            for sup in naive.classes() {
                assert_eq!(
                    naive.is_subclass(sub, sup),
                    td.is_subclass(sub, sup),
                    "subsumption verdict diverges for {sub} ⊑ {sup}",
                );
            }
        }
    }

    #[test]
    fn classify_top_down_matches_naive_on_explicit_chain() {
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // A ⊑ B ⊑ C: 3-class tower used in `classify_picks_up_
        // explicit_chain` — top-down should report the same matrix.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        assert_top_down_matches_naive(&onto);
    }

    #[test]
    fn classify_top_down_matches_naive_on_equivalent_classes() {
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // EquivalentClasses(A, B) — equivalence pairs are a subtle
        // case for the top-down hierarchy walk.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    EquivalentClasses(:A :B)\n\
)\n"
        ));
        assert_top_down_matches_naive(&onto);
    }

    #[test]
    fn classify_top_down_matches_naive_on_unsatisfiable_class() {
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // A ⊑ B ⊓ ¬B — A is unsat. Top-down's unsat-row trivial
        // fill should match naive.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A ObjectIntersectionOf(:B ObjectComplementOf(:B)))\n\
)\n"
        ));
        assert_top_down_matches_naive(&onto);
    }

    #[test]
    fn classify_top_down_matches_naive_on_hybrid_fragment() {
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        // The DisjointObjectProperties axiom forces hybrid mode.
        // Top-down's hybrid path must agree with naive.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        assert_top_down_matches_naive(&onto);
    }

    #[test]
    fn classify_top_down_handles_equivalent_classes_in_hybrid_mode() {
        // Regression test: the top-down walk only inspects *placed*
        // classes. When A and B sit at the same closure-rank
        // (`EquivalentClasses(A, B)` ⇒ both have 2 subsumers), the
        // walk for whichever class is processed first sees an empty
        // frontier and misses the equivalence in `direct_supers`.
        // The closure-seed step in the entailment-matrix builder
        // restores it. The pure-EL counterpart goes through
        // `classify_pure_el` and was never affected; we force the
        // hybrid path here with a `DisjointObjectProperties` axiom.
        // Horn shortcircuit (default ON) would route this Horn input to
        // the saturation fast path (`pure_el_mode`), so pin it off.
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    EquivalentClasses(:A :B)\n\
)\n"
        ));
        assert_top_down_matches_naive(&onto);
        let h = classify_top_down(&onto).expect("td classify");
        assert!(
            !h.stats().pure_el_mode,
            "expected hybrid mode for this fixture"
        );
        let iri_a = "http://rustdl.test/A";
        let iri_b = "http://rustdl.test/B";
        assert!(h.is_subclass(iri_a, iri_b), "A ⊑ B should hold");
        assert!(h.is_subclass(iri_b, iri_a), "B ⊑ A should hold");
    }

    #[test]
    fn classify_top_down_issues_fewer_tableau_calls_than_naive() {
        // Constructed shape: 6 classes A..F with two told subsumptions
        // (A ⊑ B, C ⊑ D), plus DisjointObjectProperties forcing the
        // hybrid path. With saturation handling the told edges, the
        // naive path still tableau-tests every remaining pair (6×5 =
        // 30 pairs, minus closure hits and unsat-row fills). The
        // top-down path walks the partial hierarchy and only probes
        // candidates encountered during descent — should issue
        // strictly fewer subsumption calls.
        //
        // This is a regression-test against accidental degradation of
        // the top-down algorithm into "test every pair anyway."
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(Class(:E))\n\
    Declaration(Class(:F))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:C :D)\n\
)\n"
        ));
        // Pin the walk path: the Horn shortcircuit (default ON) bypasses
        // both classify_n2 and classify_top_down, zeroing tableau calls.
        let _env = EnvGuard::set(&[("RUSTDL_HORN_SHORTCIRCUIT", "0")]);
        let naive = classify_n2(&onto).expect("naive");
        let td = classify_top_down(&onto).expect("top-down");
        let naive_calls = naive.stats().tableau_subsumption_calls;
        let td_calls = td.stats().tableau_subsumption_calls;
        assert!(
            td_calls < naive_calls,
            "top-down should issue fewer tableau subsumption calls than naive — \
             naive={naive_calls} top-down={td_calls}",
        );
        // Sanity: outputs still match.
        assert_top_down_matches_naive(&onto);
    }

    /// Saturation-only is a sound under-approximation: every
    /// subsumption it reports must hold in the full hierarchy.
    /// A pure-EL chain is the easy case — both classifiers agree
    /// exactly because no tableau reasoning is needed.
    #[test]
    fn classify_saturation_only_matches_full_on_pure_el_chain() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let full = classify(&onto).expect("full classify");
        let sat = classify_saturation_only(&onto).expect("saturation-only");
        assert_eq!(full.classes(), sat.classes());
        for sub in full.classes() {
            for sup in full.classes() {
                let full_v = full.is_subclass(sub, sup);
                let sat_v = sat.is_subclass(sub, sup);
                if sat_v {
                    assert!(
                        full_v,
                        "saturation-only reported {sub} ⊑ {sup} but full did not — soundness violated",
                    );
                }
                assert_eq!(
                    full_v, sat_v,
                    "on a pure-EL chain both classifiers must agree exactly — {sub} ⊑ {sup}: full={full_v} sat={sat_v}",
                );
            }
        }
        assert!(sat.stats().pure_el_mode);
        assert_eq!(sat.stats().tableau_subsumption_calls, 0);
        assert_eq!(sat.stats().tableau_unsat_calls, 0);
    }

    /// With `RUSTDL_HYPER_TRUST_SAT_MIN_MS=100000` (~100 s, far above any
    /// realistic wedge call), every wedge `NotSubsumed` should be
    /// distrusted and the tableau should be asked. Verified via stats:
    /// `hyper_refuted_fast_pairs > 0` proves the new code path was taken.
    ///
    /// The ontology includes an isolated class D (no `SubClassOf` axioms
    /// linking it to A/B/C). The top-down walk places B and C first,
    /// then when it processes D it cannot find D⊑B or D⊑C in the
    /// saturation closure, so it calls `subsumes_via_tableau` for those
    /// pairs — both produce a wedge `NotSubsumed`. With the threshold
    /// set to 100 000 ms every such verdict is fast-refuted, exercising
    /// the new code path.
    ///
    /// SAFETY: env-var mutation; tests in this module that mutate
    /// `RUSTDL_HYPER_TRUST_SAT_MIN_MS` must run with --test-threads=1.
    /// Also disables `RUSTDL_LABEL_HEURISTIC` so the per-class label
    /// cache (Phase 7) doesn't prune the D⊑B/D⊑C non-subsumptions
    /// before they reach the wedge — the cache would soundly catch
    /// them, but that bypasses the selective-verify path under test.
    #[test]
    #[allow(unsafe_code)]
    fn selective_verify_triggers_when_threshold_high() {
        // The wedge per-pair path must be reached: disable the snapshot
        // cache (Phase 1c) and Horn shortcircuit (Phase 2b), both
        // default-ON and both intercepting these pairs before the wedge.
        let _env = EnvGuard::set(&[
            ("RUSTDL_SNAPSHOT_CAPTURE", "0"),
            ("RUSTDL_HORN_SHORTCIRCUIT", "0"),
        ]);
        let key = "RUSTDL_HYPER_TRUST_SAT_MIN_MS";
        let prev = std::env::var_os(key);
        unsafe { std::env::set_var(key, "100000") };
        let label_key = "RUSTDL_LABEL_HEURISTIC";
        let prev_label = std::env::var_os(label_key);
        unsafe { std::env::set_var(label_key, "0") };

        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let h = classify(&onto).expect("classify");
        let stats = h.stats();

        match prev {
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
        match prev_label {
            Some(v) => unsafe { std::env::set_var(label_key, v) },
            None => unsafe { std::env::remove_var(label_key) },
        }

        assert!(
            stats.hyper_refuted_fast_pairs > 0,
            "selective verify path never fired; stats = {stats:?}"
        );
        let iri = |s: &str| format!("http://rustdl.test/{s}");
        assert!(h.is_subclass(&iri("A"), &iri("B")));
        assert!(h.is_subclass(&iri("A"), &iri("C")));
        assert!(h.is_subclass(&iri("B"), &iri("C")));
        assert!(!h.is_subclass(&iri("C"), &iri("A")));
        assert!(!h.is_subclass(&iri("D"), &iri("A")));
    }

    /// With `RUSTDL_HYPER_TRUST_SAT_MIN_MS=0`, selective verification is
    /// disabled — `hyper_refuted_fast_pairs` stays at zero.
    ///
    /// Uses the same 4-class ontology as the threshold-high test so that
    /// the wedge is exercised (D⊑C? and D⊑B? are probed), but the
    /// `NotSubsumed` verdicts are trusted immediately (threshold=0 means
    /// "always trust"), so the fast-refuted counter stays at zero.
    ///
    /// SAFETY: same env-var mutation as above; --test-threads=1.
    /// Also disables `RUSTDL_LABEL_HEURISTIC` for the same reason as
    /// the threshold-high test: the cache would prune D⊑B/D⊑C before
    /// they reach the wedge, bypassing the path under test.
    #[test]
    #[allow(unsafe_code)]
    fn selective_verify_disabled_when_threshold_zero() {
        // The wedge per-pair path must be reached: disable the snapshot
        // cache (Phase 1c) and Horn shortcircuit (Phase 2b), both
        // default-ON and both intercepting these pairs before the wedge.
        let _env = EnvGuard::set(&[
            ("RUSTDL_SNAPSHOT_CAPTURE", "0"),
            ("RUSTDL_HORN_SHORTCIRCUIT", "0"),
        ]);
        let key = "RUSTDL_HYPER_TRUST_SAT_MIN_MS";
        let prev = std::env::var_os(key);
        unsafe { std::env::set_var(key, "0") };
        let label_key = "RUSTDL_LABEL_HEURISTIC";
        let prev_label = std::env::var_os(label_key);
        unsafe { std::env::set_var(label_key, "0") };

        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(Class(:D))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let h = classify(&onto).expect("classify");
        let stats = h.stats();

        match prev {
            Some(v) => unsafe { std::env::set_var(key, v) },
            None => unsafe { std::env::remove_var(key) },
        }
        match prev_label {
            Some(v) => unsafe { std::env::set_var(label_key, v) },
            None => unsafe { std::env::remove_var(label_key) },
        }

        assert_eq!(
            stats.hyper_refuted_fast_pairs, 0,
            "selective verify fired despite threshold=0; stats = {stats:?}"
        );
        assert!(
            stats.hyper_refuted_pairs > 0,
            "wedge was never exercised — test ontology doesn't reach the trusted-NotSubsumed arm; stats = {stats:?}"
        );
    }

    /// Saturation-only on a hybrid input: every reported
    /// subsumption must be entailed by the full classifier, but
    /// some subsumptions may be missed (the under-approximation
    /// semantics). Pizza's `:Pizza` ⊑ `:Thing` chain is the easy
    /// affirmative case; the negative side is implicit in the
    /// "sound under-approximation" framing.
    #[test]
    fn classify_saturation_only_is_sound_subset_of_full_on_hybrid() {
        // DisjointObjectProperties forces hybrid mode.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:s))\n\
    DisjointObjectProperties(:r :s)\n\
    SubClassOf(:A :B)\n\
    SubClassOf(:B :C)\n\
)\n"
        ));
        let full = classify(&onto).expect("full classify");
        let sat = classify_saturation_only(&onto).expect("saturation-only");
        for sub in full.classes() {
            for sup in full.classes() {
                if sat.is_subclass(sub, sup) {
                    assert!(
                        full.is_subclass(sub, sup),
                        "saturation-only reported {sub} ⊑ {sup} but full did not — soundness violated",
                    );
                }
            }
        }
        // The reported `pure_el_mode` is True regardless of whether
        // the input is structurally pure-EL — it indicates the
        // classifier *behaved* as the pure-EL path.
        assert!(sat.stats().pure_el_mode);
        assert_eq!(sat.stats().tableau_subsumption_calls, 0);
        assert_eq!(sat.stats().tableau_unsat_calls, 0);
    }

    #[test]
    fn analyze_fragment_returns_pure_el_on_minimal_el_ontology() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A :B)\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        assert_eq!(analyze_fragment(&internal), FragmentClassification::PureEl);
    }

    #[test]
    fn analyze_fragment_returns_out_of_fragment_on_disjunction() {
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A ObjectUnionOf(:B :C))\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        assert_eq!(
            analyze_fragment(&internal),
            FragmentClassification::OutOfFragment
        );
    }

    #[test]
    fn analyze_fragment_returns_out_of_fragment_on_inverse_role() {
        // Pin `RUSTDL_FRAGMENT_BARE_DECL` OFF (no longer the default since 0.4.7): this fixture is a
        // bare inverse-pair declaration over two roles nothing reads, which the
        // flag deliberately admits to the EL fragment. Taking the shared env
        // lock also stops a concurrently-running bare-decl canary from leaking
        // its `=1` into this test.
        let _env = EnvGuard::set(&[("RUSTDL_FRAGMENT_BARE_DECL", "0")]);
        // InverseObjectProperties — clearly outside EL+. Phase 4b
        // shipped before Horn detection landed; the test name carries
        // that history. Phase 4c re-targets the assertion to accept
        // either Horn or OutOfFragment (depending on the clausifier's
        // behaviour on this minimal shape) — the test's purpose is to
        // confirm we don't regress to `PureEl` on a non-EL input.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:r_inv))\n\
    InverseObjectProperties(:r :r_inv)\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let result = analyze_fragment(&internal);
        assert_ne!(
            result,
            FragmentClassification::PureEl,
            "InverseObjectProperties is non-EL — must not classify as PureEl",
        );
    }

    // ── Phase D10: saturator_complete_fragment gate (the sound
    // Horn-shortcircuit trigger). NEGATIVES carry the soundness weight: a
    // construct the saturator can't fully reason over must NOT pass, or the
    // shortcircuit silently misses entailments and reports complete.

    fn internal_of(body: &str) -> InternalOntology {
        let onto = parse(&format!(
            "{HEADER}Ontology(<http://rustdl.test/t>\n{body}\n)\n"
        ));
        owl_dl_core::convert::convert_ontology(&onto).expect("convert")
    }

    #[test]
    fn saturator_fragment_accepts_el_plus_functional() {
        // EL concepts (∃, ⊓) + a Functional role characteristic — the
        // GALEN/notgalen shape. Must stay on the fast path. Functional AND
        // transitive on one role is outside OWL 2 DL (#692): the saturator skips
        // its merge there, so the gate must reject it (#705 review F1).
        let body = |extra: &str| {
            format!(
                "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(ObjectProperty(:t))\n\
    FunctionalObjectProperty(:r)\n\
    {extra}\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B :A)))\n"
            )
        };
        assert!(
            saturator_complete_fragment(&internal_of(&body("TransitiveObjectProperty(:t)"))),
            "EL + functional (transitive elsewhere) must be in the saturator fragment"
        );
        assert!(
            !saturator_complete_fragment(&internal_of(&body("TransitiveObjectProperty(:r)"))),
            "functional on a transitive role must leave the saturator fragment"
        );
    }

    #[test]
    fn saturator_fragment_rejects_forall() {
        // The proven silent-miss shape: ∀ + disjointness is clausal-Horn but
        // the saturator has no ∀-rule. Must FALL BACK (predicate false).
        let i = internal_of(
            "    Declaration(Class(:C))\n\
    Declaration(Class(:K3))\n\
    Declaration(Class(:K1020))\n\
    Declaration(ObjectProperty(:p))\n\
    SubClassOf(:C ObjectIntersectionOf(ObjectSomeValuesFrom(:p :K3) ObjectAllValuesFrom(:p :K1020)))\n\
    DisjointClasses(:K3 :K1020)\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "∀ (ObjectAllValuesFrom) must drop out of the saturator fragment"
        );
    }

    #[test]
    fn saturator_fragment_rejects_max_cardinality() {
        // ≤n is only handled in the narrow unqualified+functional path — not
        // a general subsumption rule. Conservatively reject (the advisor's
        // 'you suspect ≤n' — pinned).
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectMaxCardinality(1 :r :B))\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "≤n cardinality must drop out of the saturator fragment"
        );
    }

    #[test]
    fn saturator_fragment_rejects_user_unqualified_max_without_functional() {
        // The FP-CRITICAL guard for the functional-enforcement fragment fix:
        // a user-written UNQUALIFIED `≤1 r` (Max(1,r,Top)) with NO
        // `FunctionalObjectProperty(r)` declaration must STILL reject — the
        // saturator has no bitset to enforce it, so accepting it would be a
        // silently-dropped real `≤1` (the D10 unsound-completeness bug class).
        // Only the conversion-DERIVED shape (backed by FunctionalRole) is
        // accepted.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(ObjectSomeValuesFrom(:r owl:Thing) ObjectMaxCardinality(1 :r))\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "user unqualified ≤1 r WITHOUT FunctionalObjectProperty must reject"
        );
    }

    #[test]
    fn saturator_fragment_accepts_derived_functional_max_gci() {
        // The conversion-derived `∃r.⊤ ⊑ ≤1 r` GCI (emitted by
        // derive_functional_max_cardinality for a FunctionalObjectProperty)
        // must be RECOGNIZED so an EL+functional ontology stays on the fast
        // path. We exercise it through convert_ontology (which emits the GCI),
        // so a plain EL + functional ontology must remain in-fragment — the
        // derived Max GCI it now carries must not kick it out.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    FunctionalObjectProperty(:r)\n\
    SubClassOf(:A ObjectSomeValuesFrom(:r :B))\n",
        );
        // Sanity: the derived GCI is actually present (Some(r,Top) ⊑ Max(1,r,Top)).
        let has_derived = i.axioms.iter().any(|ax| {
            if let Axiom::SubClassOf { sub, sup } = ax {
                matches!(i.concepts.get(*sup), ConceptExpr::Max(1, _, f)
                    if matches!(i.concepts.get(*f), ConceptExpr::Top))
                    && matches!(i.concepts.get(*sub), ConceptExpr::Some(_, f)
                        if matches!(i.concepts.get(*f), ConceptExpr::Top))
            } else {
                false
            }
        });
        assert!(
            has_derived,
            "conversion must emit the derived ∃r.⊤ ⊑ ≤1 r GCI"
        );
        assert!(
            saturator_complete_fragment(&i),
            "EL + functional with the DERIVED ≤1 GCI must stay in the saturator fragment"
        );
    }

    #[test]
    fn saturator_fragment_accepts_disjoint_without_functional() {
        // No functional/inverse-functional roles ⇒ the disjoint×functional
        // interaction is absent, so DisjointClasses is now in the complete
        // fragment (one-pass fast path). The DisjointnessClash rule + unsat
        // back-prop are complete on EL+disjoint-no-functional by construction.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    DisjointClasses(:A :B)\n",
        );
        assert!(
            saturator_complete_fragment(&i),
            "DisjointClasses with no functional roles must be in the complete fragment"
        );
    }

    #[test]
    fn saturator_fragment_rejects_disjoint_with_functional() {
        // Functional role present ⇒ the disjoint×functional-merge interaction
        // is unproven, so the ontology conservatively falls to the hybrid path.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    FunctionalObjectProperty(:r)\n\
    DisjointClasses(:A :B)\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "DisjointClasses + a functional role must fall back to the hybrid path"
        );
    }

    #[test]
    fn tbox_fragment_accepts_el_tbox_with_abox() {
        // Lever 1: an EL TBox (A ⊑ B) carrying a nominal-free ABox must be
        // eligible for the saturation fast path — the ABox is irrelevant to
        // class subsumption. Without Lever 1 the ClassAssertion kicks it to the
        // O(n²) hybrid loop (the ORE ore_ont_1043 DNF shape).
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(NamedIndividual(:x))\n\
    SubClassOf(:A :B)\n\
    ClassAssertion(:A :x)\n",
        );
        assert!(
            !is_pure_el(&i),
            "sanity: the full-axiom gate rejects it (ABox present)"
        );
        assert!(
            tbox_only_saturator_eligible(&i),
            "EL TBox + nominal-free ABox must be Lever-1 fast-path eligible"
        );
    }

    #[test]
    fn tbox_fragment_rejects_nominal_abox() {
        // A nominal in the TBox (ObjectHasValue → ConceptExpr::Nominal) makes
        // the ABox subsumption-relevant, so Lever 1 must NOT fire.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(NamedIndividual(:x))\n\
    SubClassOf(:A ObjectHasValue(:r :x))\n\
    ClassAssertion(:A :x)\n",
        );
        assert!(
            !tbox_only_saturator_eligible(&i),
            "an ontology using nominals must be excluded from Lever 1"
        );
    }

    #[test]
    fn tbox_fragment_rejects_forall_tbox() {
        // Out-of-fragment TBox (∀) must reject even with the ABox stripped —
        // the D10 unsound-completeness guard carries into the TBox-only view.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    Declaration(NamedIndividual(:x))\n\
    SubClassOf(:A ObjectAllValuesFrom(:r :B))\n\
    ClassAssertion(:A :x)\n",
        );
        assert!(
            !tbox_only_saturator_eligible(&i),
            "a ∀ in the TBox must reject even under the TBox-only view"
        );
    }

    #[test]
    fn bot_lowered_disjointness_is_pure_el() {
        // Lever 1b: an explicit `A ⊓ B ⊑ ⊥` (SubClassOf(And, owl:Nothing)) is a
        // sound EL disjointness/unsat the saturator handles completely. With no
        // functional role it must be in the pure-EL fast path. RED before Bot ∈
        // is_el_concept.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A :B)\n\
    SubClassOf(ObjectIntersectionOf(:A :B) owl:Nothing)\n",
        );
        assert!(
            is_pure_el(&i),
            "EL + `A⊓B⊑⊥` (no functional) must be pure-EL fast-path eligible"
        );
    }

    #[test]
    fn saturator_fragment_accepts_atomic_unsat() {
        // A plain `A ⊑ ⊥` (single-class unsatisfiability) carries no
        // functional-merge interaction, so it stays in-fragment even with a
        // functional role present.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(ObjectProperty(:r))\n\
    FunctionalObjectProperty(:r)\n\
    SubClassOf(:A owl:Nothing)\n",
        );
        assert!(
            saturator_complete_fragment(&i),
            "atomic `A⊑⊥` + functional must stay in the saturator fragment"
        );
    }

    #[test]
    fn saturator_fragment_rejects_conjunctive_bot_with_functional() {
        // FP-CRITICAL: `A⊓B⊑⊥` is disjointness(A,B); combined with a functional
        // role it is the UNPROVEN disjoint×functional-merge interaction the gate
        // deliberately excludes. It must fall back to the hybrid path (same
        // policy as a native DisjointClasses + functional).
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    FunctionalObjectProperty(:r)\n\
    SubClassOf(ObjectIntersectionOf(:A :B) owl:Nothing)\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "conjunctive `A⊓B⊑⊥` + functional (disjoint×functional) must fall back"
        );
    }

    #[test]
    fn tbox_fragment_inert_without_abox() {
        // No ABox ⇒ Lever 1 is inert (the ordinary gate already decides). Guards
        // against changing ABox-free classification behaviour.
        let i = internal_of(
            "    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    SubClassOf(:A :B)\n",
        );
        assert!(
            !tbox_only_saturator_eligible(&i),
            "no ABox ⇒ Lever 1 must be inert"
        );
    }

    #[test]
    fn saturator_fragment_rejects_disjoint_union() {
        // DisjointUnion carries a disjunctive covering (class ≡ ⊔members), which
        // is out-of-fragment (Or): the saturator's union rules are incomplete, they do
        // not reason by cases. So it must stay on the hybrid path — even with no
        // functional roles.
        let i = internal_of(
            "    Declaration(Class(:P))\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    DisjointUnion(:P :A :B)\n",
        );
        assert!(
            !saturator_complete_fragment(&i),
            "DisjointUnion must NOT be in the complete fragment (disjunctive covering, incomplete in the saturator)"
        );
    }

    #[test]
    fn analyze_fragment_returns_horn_on_inverse_role_subclass() {
        // Non-EL (inverse role in the SubClassOf RHS) but Horn-
        // shaped: a single sub-implies-single-head subsumption. The
        // clausifier should emit Horn clauses with no deferred
        // axioms, putting the ontology in the Horn fragment.
        //
        // If the clausifier happens to defer this exact shape the
        // result will land as OutOfFragment instead. The assertion
        // accepts either Horn-or-OutOfFragment; the test still rules
        // out a spurious PureEl. The Horn-positive case is verified
        // empirically on the corpus check in step 5 of the Phase 4c
        // plan.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(ObjectProperty(:r))\n\
    SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B))\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let result = analyze_fragment(&internal);
        assert_ne!(
            result,
            FragmentClassification::PureEl,
            "inverse role in RHS is non-EL — must not classify as PureEl",
        );
        assert!(
            matches!(
                result,
                FragmentClassification::Horn | FragmentClassification::OutOfFragment
            ),
            "expected Horn or OutOfFragment, got {result:?}",
        );
    }

    #[test]
    fn analyze_fragment_returns_out_of_fragment_on_disjunctive_axiom() {
        // ObjectUnionOf in SubClassOf RHS forces a disjunctive head
        // in the clausified form — stats.disjunctive > 0 ⇒
        // OutOfFragment. Distinct from the
        // `analyze_fragment_returns_out_of_fragment_on_disjunction`
        // test above (which exercises the same shape) — this one
        // documents the precise Phase 4c detection contract.
        let onto = parse(&format!(
            "{HEADER}\
Ontology(<http://rustdl.test/test>\n\
    Declaration(Class(:A))\n\
    Declaration(Class(:B))\n\
    Declaration(Class(:C))\n\
    SubClassOf(:A ObjectUnionOf(:B :C))\n\
)\n"
        ));
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        assert_eq!(
            analyze_fragment(&internal),
            FragmentClassification::OutOfFragment,
        );
    }

    /// The `undecided_pairs()` set length must equal `timed_out_pairs`
    /// count — consistency invariant for the anytime calibration contract.
    /// Uses a tiny out-of-EL ontology (`∀`-axiom + existential) that
    /// falls through to the per-pair tableau path, with a 1 ms deadline
    /// so at least some pairs may time out in CI; even if none do, the
    /// invariant `len == count` must hold.
    #[test]
    fn undecided_pairs_reports_timed_out_subsumptions() {
        let src = "Prefix(:=<http://t/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(\n\
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(ObjectProperty(:r))\n\
  SubClassOf(:A ObjectAllValuesFrom(:r :B))\n\
  SubClassOf(:A ObjectSomeValuesFrom(:r owl:Thing))\n)\n";
        let onto = parse(src);
        let h =
            classify_with_timeout(&onto, std::time::Duration::from_millis(1)).expect("classify");
        // The set length plus the cut pairs the #448 closure recovered must equal the
        // count stat (consistency), regardless of whether this tiny ontology times out.
        assert_eq!(
            h.undecided_pairs().len() + recovered_cuts(&h),
            h.stats().timed_out_pairs
        );
    }

    /// Global wall-clock deadline is sound and bounded.
    ///
    /// Uses a tiny pure-EL ontology to check the told-subsumption path
    /// (A ⊑ B survives any budget via saturation, never probed) plus an
    /// out-of-EL ontology (∀+∃, falls through to the tableau path) to
    /// confirm the deadline actually bounds the wall and that
    /// `undecided_pairs().len() == stats().timed_out_pairs` (anytime
    /// invariant).
    #[test]
    fn global_deadline_is_sound_and_bounded() {
        use std::time::{Duration, Instant};

        // Tiny pure-EL ontology: A ⊑ B is a told subsumption, decided by the
        // saturation closure before any probe is issued. Survives even a near-zero budget.
        let src_el = "Prefix(:=<http://t/>)\n\
Ontology(\n  Declaration(Class(:A)) Declaration(Class(:B))\n  SubClassOf(:A :B)\n)\n";
        let onto_el = parse(src_el);
        let t0 = Instant::now();
        let h_el = classify_with_global_deadline(&onto_el, Duration::from_millis(50))
            .expect("classify pure-EL");
        assert!(
            t0.elapsed() < Duration::from_secs(5),
            "global deadline must bound the wall (pure-EL path)"
        );
        // A ⊑ B is told/saturator-decided (not probe-gated), so it survives a tiny budget.
        assert!(
            h_el.is_subclass("http://t/A", "http://t/B"),
            "told subsumption A ⊑ B must survive global deadline"
        );
        // Anytime invariant holds even when nothing times out.
        assert_eq!(
            h_el.undecided_pairs().len() + recovered_cuts(&h_el),
            h_el.stats().timed_out_pairs
        );

        // Out-of-EL ontology (∀ + ∃): forces the tableau path, exercising the
        // actual deadline threading. A 1 ms global budget means most pairs will
        // time out; that's fine — we only check the wall bound and the invariant.
        let src_oe = "Prefix(:=<http://t/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(\n\
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(ObjectProperty(:r))\n\
  SubClassOf(:A ObjectAllValuesFrom(:r :B))\n\
  SubClassOf(:A ObjectSomeValuesFrom(:r owl:Thing))\n)\n";
        let onto_oe = parse(src_oe);
        let t1 = Instant::now();
        let h_oe = classify_with_global_deadline(&onto_oe, Duration::from_millis(1))
            .expect("classify out-of-EL");
        assert!(
            t1.elapsed() < Duration::from_secs(5),
            "global deadline must bound the wall (out-of-EL path)"
        );
        // Anytime invariant: every timed-out pair is recorded in undecided_pairs().
        assert_eq!(
            h_oe.undecided_pairs().len() + recovered_cuts(&h_oe),
            h_oe.stats().timed_out_pairs,
            "undecided_pairs() must mirror timed_out_pairs count, less #448 recoveries"
        );
    }

    /// Cut pairs (`i != j`) that the #448 closure recovered: entailed after all, so
    /// `undecided_pairs()` leaves them out.
    fn recovered_cuts(h: &Classification) -> usize {
        h.stats
            .timed_out_pair_ids
            .iter()
            .filter(|&&(i, j)| i != j && h.entails(i as usize, j as usize))
            .count()
    }

    // ───────────────────────────────────────────────────────────────────────
    // #448: `EntailmentMatrix::close_transitively` (`RUSTDL_CLASSIFY_CLOSE_MATRIX`).
    // ───────────────────────────────────────────────────────────────────────

    fn matrix_from(rows: &[Vec<usize>], dense: bool) -> EntailmentMatrix {
        let n = rows.len();
        let mut m = if dense {
            EntailmentMatrix::Dense((0..n).map(|_| FixedBitSet::with_capacity(n)).collect())
        } else {
            EntailmentMatrix::Sparse(vec![Vec::new(); n])
        };
        for (i, r) in rows.iter().enumerate() {
            for &j in r {
                m.insert(i, j);
            }
        }
        m
    }

    fn rows_of(m: &EntailmentMatrix) -> Vec<Vec<usize>> {
        (0..m.len()).map(|i| m.row_ascending(i)).collect()
    }

    /// Reference closure: a naive fixpoint over the satisfiable rows.
    fn naive_closure(rows: &[Vec<usize>], unsat: &HashSet<usize>) -> Vec<Vec<usize>> {
        let mut r: Vec<std::collections::BTreeSet<usize>> =
            rows.iter().map(|x| x.iter().copied().collect()).collect();
        loop {
            let mut changed = false;
            for i in 0..r.len() {
                if unsat.contains(&i) {
                    continue;
                }
                let cur: Vec<usize> = r[i].iter().copied().collect();
                for k in cur {
                    let add: Vec<usize> = r[k].iter().copied().collect();
                    for x in add {
                        changed |= r[i].insert(x);
                    }
                }
            }
            if !changed {
                break;
            }
        }
        r.into_iter().map(|s| s.into_iter().collect()).collect()
    }

    /// Close `rows` in both arms; both must give `want` and report `added`.
    fn assert_closes_to(rows: &[Vec<usize>], unsat: &HashSet<usize>, want: &[Vec<usize>]) {
        let added_want: usize = want.iter().zip(rows).map(|(w, r)| w.len() - r.len()).sum();
        for dense in [true, false] {
            let mut m = matrix_from(rows, dense);
            let added = m.close_transitively(unsat);
            assert_eq!(rows_of(&m), want, "dense={dense}");
            assert_eq!(added, added_want, "added count, dense={dense}");
        }
    }

    #[test]
    fn close_matrix_closes_a_chain() {
        // 0 ⊑ 1 ⊑ 2 with (0, 2) cut.
        let rows = vec![vec![0, 1], vec![1, 2], vec![2]];
        assert_closes_to(
            &rows,
            &HashSet::new(),
            &[vec![0, 1, 2], vec![1, 2], vec![2]],
        );
    }

    #[test]
    fn close_matrix_closes_an_equivalence_component() {
        // 0 ≡ 1 (a cycle), 1 ⊑ 2 ⊑ 3, with (0, 2), (0, 3) and (1, 3) cut.
        let rows = vec![vec![0, 1], vec![0, 1, 2], vec![2, 3], vec![3]];
        let all = vec![0, 1, 2, 3];
        assert_closes_to(
            &rows,
            &HashSet::new(),
            &[all.clone(), all, vec![2, 3], vec![3]],
        );
    }

    #[test]
    fn close_matrix_leaves_unsat_rows_elided() {
        // 2 is unsat (row elided, never a column of a satisfiable row).
        let rows = vec![vec![0, 1], vec![1, 3], vec![], vec![3]];
        let unsat: HashSet<usize> = [2].into_iter().collect();
        assert_closes_to(&rows, &unsat, &[vec![0, 1, 3], vec![1, 3], vec![], vec![3]]);
    }

    /// A satisfiable row holding an unsat column (the top-down seed keeps a told unsat
    /// super when the class's own unsat probe was cut): the closure used to index the
    /// column's member-less component and panic. Now the column is carried along.
    #[test]
    fn close_matrix_carries_an_unsat_column_through_a_chain() {
        // 0 ⊑ 1 ⊑ 2, with 2 unsat but recorded in 1's row; (0, 2) missing.
        let rows = vec![vec![0, 1], vec![1, 2], vec![]];
        let unsat: HashSet<usize> = [2].into_iter().collect();
        assert_closes_to(&rows, &unsat, &[vec![0, 1, 2], vec![1, 2], vec![]]);
    }

    #[test]
    fn close_matrix_carries_an_unsat_column_through_an_equivalence() {
        // 0 ≡ 1, only 1 records the unsat 3; 2 ⊑ 0 records neither 1 nor 3.
        let rows = vec![vec![0, 1], vec![0, 1, 3], vec![0, 2], vec![]];
        let unsat: HashSet<usize> = [3].into_iter().collect();
        assert_closes_to(
            &rows,
            &unsat,
            &[vec![0, 1, 3], vec![0, 1, 3], vec![0, 1, 2, 3], vec![]],
        );
    }

    #[test]
    fn close_matrix_is_a_no_op_on_a_transitive_matrix() {
        let rows = vec![vec![0, 1, 2], vec![1, 2], vec![2], vec![1, 2, 3]];
        assert_closes_to(&rows, &HashSet::new(), &rows);
    }

    /// Random matrices (reflexive satisfiable rows, cycles, unsat rows, and unsat
    /// columns in satisfiable rows), both arms, against the naive fixpoint. Every fourth
    /// `n` is past 64, so the dense merge spans two words. A second pass must add
    /// nothing.
    #[test]
    fn close_matrix_matches_a_naive_closure_on_random_matrices() {
        let mut state: u64 = 0x448;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as usize
        };
        for case in 0..120 {
            // Every fourth case spans two words (n in 65..105); the naive reference is
            // cubic, so the rest stay small.
            let n = if case % 4 == 0 {
                65 + next() % 40
            } else {
                2 + next() % 40
            };
            // Half the cases allow unsat columns in satisfiable rows ("strays").
            let strays = case % 2 == 1;
            let unsat: HashSet<usize> = (0..n).filter(|_| next() % 10 == 0).collect();
            let rows: Vec<Vec<usize>> = (0..n)
                .map(|i| {
                    if unsat.contains(&i) {
                        return Vec::new();
                    }
                    let mut r: Vec<usize> = (0..n)
                        .filter(|&j| j != i && (strays || !unsat.contains(&j)) && next() % 12 == 0)
                        .collect();
                    r.push(i);
                    r.sort_unstable();
                    r
                })
                .collect();
            let want = naive_closure(&rows, &unsat);
            assert_closes_to(&rows, &unsat, &want);
            for dense in [true, false] {
                let mut m = matrix_from(&want, dense);
                assert_eq!(
                    m.close_transitively(&unsat),
                    0,
                    "second pass, dense={dense}"
                );
            }
        }
    }

    /// Iterative Tarjan: no recursion, so a deep hierarchy cannot overflow the stack.
    /// Components come out in completion order (reachable ones first).
    #[test]
    fn tarjan_components_handles_a_deep_chain() {
        let n = 200_000u32;
        let succ: Vec<Vec<u32>> = (0..n)
            .map(|i| if i + 1 < n { vec![i + 1] } else { vec![] })
            .collect();
        let comp = tarjan_components(&succ);
        assert!(
            comp.windows(2).all(|w| w[0] > w[1]),
            "a successor finishes first"
        );
        let cyc = vec![vec![1], vec![2], vec![0, 3], vec![]];
        let c = tarjan_components(&cyc);
        assert!(c[0] == c[1] && c[1] == c[2] && c[3] < c[0]);
    }

    const CUT_SRC: &str = "Prefix(:=<http://t/>)\n\
Ontology(\n\
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
  Declaration(Class(:E)) Declaration(Class(:F))\n\
  SubClassOf(:A :B) SubClassOf(:B :C)\n\
  SubClassOf(:D ObjectUnionOf(:E :F))\n)\n";

    /// #448 end to end, through the deterministic cut hook, on both drivers. With
    /// `A ⊑ C` cut, the flag-OFF object denies what its own `direct_subsumers` chain
    /// implies; the flag-ON object recovers it, drops it from `undecided_pairs()`, and
    /// keeps `timed_out_pairs` (a cut still happened). The direct relation is the same.
    #[test]
    fn close_matrix_recovers_a_cut_pair_on_both_drivers() {
        let onto = parse(CUT_SRC);
        let (a, b, c) = ("http://t/A", "http://t/B", "http://t/C");
        type Driver = fn(&SetOntology<RcStr>) -> Result<Classification, ReasonError>;
        let drivers: [(&str, Driver); 2] = [("top-down", classify), ("n2", classify_n2)];
        for (name, drive) in drivers {
            let off = {
                let _g = EnvGuard::set(&[
                    ("RUSTDL_CLASSIFY_TEST_CUT_PAIRS", "http://t/A http://t/C"),
                    ("RUSTDL_CLASSIFY_CLOSE_MATRIX", "0"),
                ]);
                drive(&onto).expect("classify")
            };
            let on = {
                let _g = EnvGuard::set(&[
                    ("RUSTDL_CLASSIFY_TEST_CUT_PAIRS", "http://t/A http://t/C"),
                    ("RUSTDL_CLASSIFY_CLOSE_MATRIX", "1"),
                ]);
                drive(&onto).expect("classify")
            };
            assert_eq!(
                off.stats().fragment,
                FragmentClassification::OutOfFragment,
                "{name}"
            );
            assert!(!off.is_subclass(a, c), "{name}: the hook must cut A ⊑ C");
            assert!(off.is_subclass(a, b) && off.is_subclass(b, c), "{name}");
            assert_eq!(off.undecided_pairs(), vec![(a, c)], "{name}");
            assert!(on.is_subclass(a, c), "{name}: the closure recovers A ⊑ C");
            assert!(on.undecided_pairs().is_empty(), "{name}");
            assert_eq!(
                on.stats().timed_out_pairs,
                1,
                "{name}: the cut is still reported"
            );
            assert_eq!(on.stats().matrix_closure_added_pairs, 1, "{name}");
            assert_eq!(off.stats().matrix_closure_added_pairs, 0, "{name}");
            for x in [a, b, c, "http://t/D"] {
                assert_eq!(
                    on.direct_subsumers(x),
                    off.direct_subsumers(x),
                    "{name}: {x}"
                );
            }
        }
    }

    /// The answer as `classify --json` reports it (taxonomy edges plus equivalence
    /// groups), closed transitively. Unsat classes have no taxonomy edges.
    fn answer_closure(h: &Classification) -> BTreeSet<(String, String)> {
        let mut edges = BTreeSet::new();
        for c in h.classes() {
            for s in h.taxonomy_direct_subsumers(c) {
                edges.insert((c.clone(), s.to_owned()));
            }
            for e in h.equivalent_classes(c) {
                edges.insert((c.clone(), e.to_owned()));
                edges.insert((e.to_owned(), c.clone()));
            }
        }
        loop {
            let mut add = Vec::new();
            for (a, b) in &edges {
                for (c, d) in edges.range((b.clone(), String::new())..) {
                    if c != b {
                        break;
                    }
                    if a != d && !edges.contains(&(a.clone(), d.clone())) {
                        add.push((a.clone(), d.clone()));
                    }
                }
            }
            if add.is_empty() {
                return edges;
            }
            edges.extend(add);
        }
    }

    const CUT_EQ_SRC: &str = "Prefix(:=<http://t/>)\n\
Ontology(\n\
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))\n\
  Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:H))\n\
  SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:C :D) EquivalentClasses(:E :B)\n\
  SubClassOf(:G ObjectUnionOf(:F :H))\n)\n";

    /// #448 F3: on an incomplete run the closure changes the reported Hasse rows and
    /// equivalence groups, but not what they mean. With several cuts along a chain
    /// and through an equivalence, the transitive closure of the reported answer is
    /// identical with the flag OFF and ON; with it ON, `is_subclass` agrees with that
    /// closure on every pair (the R3.3 law), and with it OFF it does not (so the
    /// check can fail).
    #[test]
    fn close_matrix_keeps_the_answer_closure_and_makes_is_subclass_agree() {
        let onto = parse(CUT_EQ_SRC);
        let cuts = "http://t/A http://t/C;http://t/A http://t/D;http://t/B http://t/D;\
                    http://t/E http://t/D;http://t/E http://t/C";
        type Driver = fn(&SetOntology<RcStr>) -> Result<Classification, ReasonError>;
        let drivers: [(&str, Driver); 2] = [("top-down", classify), ("n2", classify_n2)];
        for (name, drive) in drivers {
            let run = |flag: &str| {
                let _g = EnvGuard::set(&[
                    ("RUSTDL_CLASSIFY_TEST_CUT_PAIRS", cuts),
                    ("RUSTDL_CLASSIFY_CLOSE_MATRIX", flag),
                ]);
                drive(&onto).expect("classify")
            };
            let (off, on) = (run("0"), run("1"));
            assert_eq!(
                off.stats().fragment,
                FragmentClassification::OutOfFragment,
                "{name}"
            );
            assert!(
                off.stats().timed_out_pairs >= 3,
                "{name}: the cuts must land"
            );
            let (c_off, c_on) = (answer_closure(&off), answer_closure(&on));
            assert_eq!(c_off, c_on, "{name}: the answer's closure moved");
            let disagree = |h: &Classification, clo: &BTreeSet<(String, String)>| {
                let mut v = Vec::new();
                for x in h.classes() {
                    for y in h.classes() {
                        if x != y && h.is_subclass(x, y) != clo.contains(&(x.clone(), y.clone())) {
                            v.push((x.clone(), y.clone()));
                        }
                    }
                }
                v
            };
            assert_eq!(disagree(&on, &c_on), Vec::new(), "{name}: ON violates R3.3");
            assert!(
                !disagree(&off, &c_off).is_empty(),
                "{name}: the check cannot fail"
            );
            assert!(on.stats().matrix_closure_added_pairs >= 3, "{name}");
        }
    }

    /// Global deadline must bound the label-cache build phase, not just
    /// the per-pair probe phase. Without the fix, each label-build call
    /// uses a fresh 5000 ms per-class budget regardless of the global
    /// deadline — on a stalling ontology (∃R.B ⊓ ∀R.C with B⊓C⊑⊥) the
    /// label-cache build alone could run for many seconds. With the fix the
    /// per-class deadline is capped at the global deadline, so the whole
    /// classify call returns well within the budget.
    #[test]
    fn global_deadline_bounds_label_cache_build() {
        use std::time::{Duration, Instant};
        // Out-of-EL input that forces the hybrid path and exercises the
        // label-cache build (∃R + ∀R + disjointness clash → ¬pure-EL).
        // The `owl:Nothing` sink makes A unsatisfiable so the label build
        // must run the wedge per class.
        let src = "Prefix(:=<http://t/>)\n\
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
Ontology(\n  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n  \
Declaration(ObjectProperty(:r))\n  \
SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:A ObjectAllValuesFrom(:r :C))\n  \
SubClassOf(ObjectIntersectionOf(:B :C) owl:Nothing)\n)\n";
        let onto = parse(src);
        let t0 = Instant::now();
        let _h = classify_with_global_deadline(&onto, Duration::from_millis(100))
            .expect("classify with global deadline");
        assert!(
            t0.elapsed() < Duration::from_secs(3),
            "global deadline must bound label-cache build: {:?}",
            t0.elapsed()
        );
    }
}

/// #613 review: `merge_complex_disjoint_tiers` on hand-built classifications, one
/// branch each.
#[cfg(test)]
mod complex_disjoint_merge_tests {
    use super::*;

    /// `n` classes `C0..`, the given `i ⊑ j` rows (plus reflexive ones for the
    /// satisfiable classes), the given unsatisfiable classes, and `cut` cut pairs.
    fn cls(n: usize, rows: &[(usize, usize)], unsat: &[usize], cut: usize) -> Classification {
        let classes: Vec<String> = (0..n).map(|i| format!("C{i}")).collect();
        let index = classes
            .iter()
            .enumerate()
            .map(|(i, c)| (c.clone(), i))
            .collect();
        let mut entailed = EntailmentMatrix::new(n);
        let unsatisfiable_idxs: HashSet<usize> = unsat.iter().copied().collect();
        for i in (0..n).filter(|i| !unsatisfiable_idxs.contains(i)) {
            entailed.insert(i, i);
        }
        for &(i, j) in rows {
            entailed.insert(i, j);
        }
        Classification {
            classes,
            index,
            entailed,
            unsatisfiable_idxs,
            stats: ClassificationStats {
                timed_out_pairs: cut,
                ..ClassificationStats::default()
            },
            direct_index: std::sync::OnceLock::new(),
            skip_covered_supers: false,
        }
    }

    #[test]
    fn newly_empty_super_closes_subclasses_and_equivalences() {
        let mut c = cls(5, &[(0, 1), (1, 2), (2, 1), (2, 3)], &[], 0);
        c.unsatisfiable_idxs.insert(3);
        close_unsatisfiable(
            &mut c.entailed,
            &mut c.unsatisfiable_idxs,
            5,
            HashMap::new(),
        );
        assert_eq!(c.equivalent_classes("C3"), ["C0", "C1", "C2", "C3"]);
        assert!(c.is_subclass("C0", "C4"));
        assert!(!c.is_subclass("C4", "C0"));
        assert!(c.entailed.row_ascending(0).is_empty());
    }

    /// #688 review: `directs_of` must stay linear on a wide antichain. Equal
    /// `|strict|` directs are never tested against each other, and many
    /// directs of distinct sizes exhaust the budget and fall back (`None`).
    #[test]
    fn directs_of_skips_ties_and_gives_up_past_its_budget() {
        // 300 supers with equal |strict| and no covering: all direct, no tests.
        let ties = DirectSubsumerIndex {
            strict: (0..300u32).map(|_| vec![1000]).collect(),
            minimal_sat: Vec::new(),
        };
        let supers: Vec<u32> = (0..300).collect();
        assert_eq!(ties.directs_of(&supers), Some(supers.clone()));
        // 300 supers of distinct sizes, none covering another: ~45k tests,
        // past 32 per super, so the caller must take the union pass.
        let distinct = DirectSubsumerIndex {
            strict: (0..300u32).map(|k| (1000..=1000 + k).collect()).collect(),
            minimal_sat: Vec::new(),
        };
        assert_eq!(distinct.directs_of(&supers), None);
        // A few of them still fit the budget.
        let few: Vec<u32> = (0..8).collect();
        assert_eq!(distinct.directs_of(&few), Some(few.clone()));
    }

    /// #688: the covered-super skip (`directs_of`) against the slow Hasse
    /// predicate, as ORDERED lists, on random matrices with unsatisfiable
    /// classes, strays and equivalence groups. On a closed matrix both fast
    /// algorithms equal the reference; on an unclosed one the exact fallback
    /// (the bit off) still does, and the skip is shown to differ somewhere, so
    /// the bit is load-bearing (forcing it true on unclosed rows is the sabotage).
    #[test]
    fn covered_super_skip_matches_the_slow_predicate_on_random_matrices() {
        let mut state: u64 = 0x688;
        let mut next = move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (state >> 33) as usize
        };
        let reference = |c: &Classification, i: usize| -> Vec<String> {
            let n = c.classes.len();
            let s: Vec<usize> = (0..n)
                .filter(|&j| j != i && c.entails(i, j) && !c.entails(j, i))
                .collect();
            s.iter()
                .copied()
                .filter(|&j| {
                    !s.iter()
                        .any(|&k| k != j && c.entails(k, j) && !c.entails(j, k))
                })
                .map(|j| c.classes[j].clone())
                .collect()
        };
        let fast = |c: &Classification, i: usize| -> Vec<String> {
            c.direct_subsumers_fast(i)
                .into_iter()
                .map(str::to_owned)
                .collect()
        };
        let mut skip_differs_unclosed = 0usize;
        let mut nonempty = 0usize;
        for case in 0..200 {
            let n = 2 + next() % 30;
            let unsat: Vec<usize> = (0..n).filter(|_| next() % 10 == 0).collect();
            let mut rows: Vec<(usize, usize)> = Vec::new();
            for i in (0..n).filter(|i| !unsat.contains(i)) {
                for j in 0..n {
                    if j != i && next() % 6 == 0 {
                        rows.push((i, j));
                    }
                }
                // Equivalence groups: a two-cycle now and then.
                if next() % 8 == 0 {
                    let j = next() % n;
                    if j != i && !unsat.contains(&j) {
                        rows.push((i, j));
                        rows.push((j, i));
                    }
                }
            }
            for closed in [false, true] {
                let mut c = cls(n, &rows, &unsat, 0);
                if closed {
                    let u = c.unsatisfiable_idxs.clone();
                    c.entailed.close_transitively(&u);
                }
                for i in (0..n).filter(|i| !unsat.contains(i)) {
                    let want = reference(&c, i);
                    nonempty += usize::from(!want.is_empty());
                    c.skip_covered_supers = false;
                    assert_eq!(
                        fast(&c, i),
                        want,
                        "case {case} closed={closed} i={i}: exact"
                    );
                    c.skip_covered_supers = true;
                    let got = fast(&c, i);
                    if closed {
                        assert_eq!(got, want, "case {case} i={i}: skip on a closed matrix");
                    } else if got != want {
                        skip_differs_unclosed += 1;
                    }
                }
            }
        }
        assert!(
            nonempty > 500,
            "too few non-empty answers ({nonempty}) to be evidence"
        );
        assert!(
            skip_differs_unclosed > 0,
            "the skip never differed on an unclosed matrix: the transitivity bit is untested"
        );
    }

    fn rows(c: &Classification) -> Vec<(usize, usize)> {
        let n = c.classes.len();
        (0..n)
            .flat_map(|i| (0..n).map(move |j| (i, j)))
            .filter(|&(i, j)| i != j && c.entails(i, j))
            .collect()
    }

    fn requiring_chain(axioms: &str) -> (InternalOntology, ReportedClasses) {
        let src = format!("Prefix(:=<http://ex/>) Ontology({axioms})");
        let (onto, _): (
            horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
            _,
        ) = horned_owl::io::ofn::reader::read(
            &mut std::io::Cursor::new(src),
            horned_owl::io::ParserConfiguration::default(),
        )
        .expect("parse");
        let internal = owl_dl_core::convert::convert_ontology(&onto).expect("convert");
        let reported = ReportedClasses::collect(&internal);
        (internal, reported)
    }

    /// m1233: the label of one class proves it empty without a guard refusal, and
    /// the classes that require it were answered by a trusted `Sat`. Nothing else
    /// asks for the closure, and it must still run.
    #[test]
    fn a_proven_empty_filler_empties_the_classes_that_require_it() {
        let (internal, reported) = requiring_chain(
            "SubClassOf(:C0 ObjectSomeValuesFrom(:r ObjectIntersectionOf(:C2 :G)))
             SubClassOf(:C2 ObjectSomeValuesFrom(:r :C1))
             SubClassOf(:C1 ObjectSomeValuesFrom(:r :C3))
             SubClassOf(:C3 ObjectSomeValuesFrom(:r :C0))",
        );
        let pos = |name: &str| {
            let iri = format!("http://ex/{name}");
            reported.iris.iter().position(|i| *i == iri).expect(name)
        };
        let n = reported.iris.len();
        let mut unsat: HashSet<usize> = [pos("C1"), pos("C2")].into();
        let mut entailed = EntailmentMatrix::new(n);
        close_empty_classes(&internal, &reported, &mut entailed, &mut unsat, n, false);
        assert_eq!(unsat, ["C0", "C1", "C2", "C3"].map(pos).into());
    }

    /// A class that only the union of the two tiers empties takes the classes
    /// that require it along.
    #[test]
    fn the_merge_applies_requirements_to_a_class_the_union_empties() {
        let w = cls(3, &[(0, 1)], &[], 0);
        let f = cls(3, &[], &[1], 0);
        let m = merge_complex_disjoint_tiers(w, f, [(0, vec![2])].into());
        assert_eq!(m.unsatisfiable_idxs, [0, 1, 2].into());
    }

    /// The full tier was cut: the weaker tier's stats stand, the cut is counted, and
    /// the full tier's positives (a subsumption, an unsatisfiable class) are kept.
    #[test]
    fn a_cut_full_tier_keeps_its_positives_and_is_counted() {
        let w = cls(3, &[], &[], 0);
        let f = cls(3, &[(0, 1)], &[2], 5);
        let m = merge_complex_disjoint_tiers(w, f, HashMap::new());
        assert!(m.entails(0, 1), "the full tier's subsumption");
        assert!(
            m.unsatisfiable_idxs.contains(&2),
            "the full tier's unsat class"
        );
        assert_eq!(m.stats.timed_out_pairs, 0, "the weaker tier's stats");
        assert_eq!(m.stats.complex_disjoint_unverified, 5);
    }

    /// The full tier finished: its stats stand, nothing is counted, and the weaker
    /// tier's positives are united in.
    #[test]
    fn a_finished_full_tier_unites_the_weaker_positives() {
        let w = cls(3, &[(0, 1)], &[], 0);
        let f = cls(3, &[(1, 2)], &[], 0);
        let m = merge_complex_disjoint_tiers(w, f, HashMap::new());
        assert!(m.entails(0, 1), "the weaker tier's subsumption");
        assert!(
            m.entails(1, 2) && m.entails(0, 2),
            "united and closed: {:?}",
            rows(&m)
        );
        assert_eq!(m.stats.complex_disjoint_unverified, 0);
    }

    /// `i ⊑ j` from one tier and `j` unsatisfiable from the other make `i`
    /// unsatisfiable, with its row elided.
    #[test]
    fn a_subsumption_into_an_unsat_class_propagates() {
        let w = cls(2, &[(0, 1)], &[], 0);
        let f = cls(2, &[], &[1], 0);
        let m = merge_complex_disjoint_tiers(w, f, HashMap::new());
        assert!(
            m.unsatisfiable_idxs.contains(&0),
            "{:?}",
            m.unsatisfiable_idxs
        );
        assert!(
            m.entailed.row_ascending(0).is_empty(),
            "unsat rows are elided"
        );
    }

    /// Tiers that disagree on the class list are not merged: the weaker one, counted.
    #[test]
    fn mismatched_class_lists_keep_the_weaker_tier() {
        let w = cls(2, &[(0, 1)], &[], 0);
        let f = cls(3, &[(1, 2)], &[], 0);
        let m = merge_complex_disjoint_tiers(w, f, HashMap::new());
        assert_eq!(m.classes.len(), 2);
        assert!(m.entails(0, 1));
        assert_eq!(m.stats.complex_disjoint_unverified, 1);
    }

    /// An inconsistency the full tier found stands, even when it was cut.
    #[test]
    fn an_inconsistent_full_tier_wins() {
        let w = cls(2, &[], &[], 0);
        let mut f = cls(2, &[], &[0, 1], 3);
        f.stats.inconsistent = true;
        let m = merge_complex_disjoint_tiers(w, f, HashMap::new());
        assert!(m.stats.inconsistent);
    }
}

#[cfg(test)]
mod pair_budget_tests {
    use super::{DEFAULT_SWEEP_BUDGET, UNBOUNDED_PAIR_TIMEOUT, pair_budgets};
    use std::time::Duration;

    #[test]
    fn explicit_unbounded_lifts_the_sweep_limit_and_none_keeps_it() {
        assert_eq!(pair_budgets(Some(UNBOUNDED_PAIR_TIMEOUT)), (None, None));
        assert_eq!(pair_budgets(None), (None, Some(DEFAULT_SWEEP_BUDGET)));
        assert_eq!(DEFAULT_SWEEP_BUDGET, Duration::from_millis(200));
        let t = Duration::from_millis(5);
        assert_eq!(pair_budgets(Some(t)), (Some(t), Some(t)));
    }
}

#[cfg(test)]
mod search_order_tests {
    #[test]
    fn the_first_group_comes_first_and_every_class_once() {
        let order = super::first_then_rest([4, 1].into_iter(), 6);
        assert_eq!(order, [vec![4, 1], vec![0, 2, 3, 5]]);
        assert_eq!(super::first_then_rest(std::iter::empty(), 2)[1], [0, 1]);
    }
}
