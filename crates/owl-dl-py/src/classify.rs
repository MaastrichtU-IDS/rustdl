//! `classify` / `classify_bytes` top-level functions + the
//! `Classification` `PyO3` class that wraps `owl_dl_reasoner::Classification`.

use owl_dl_reasoner::Classification as RsClassification;
use pyo3::prelude::*;

use crate::errors::reason_error_to_py;
use crate::load;

/// Wraps the Rust-side `Classification` for Python consumption.
#[pyclass(name = "Classification", module = "rustdl")]
pub(crate) struct PyClassification {
    inner: RsClassification,
}

impl PyClassification {
    /// Wrap a classification computed elsewhere, so a surface built on it can
    /// hand its completeness signals to Python (#391).
    pub(crate) fn new(inner: RsClassification) -> Self {
        Self { inner }
    }
}

#[pymethods]
impl PyClassification {
    /// All declared class IRIs in the ontology, insertion order.
    #[getter]
    fn classes(&self) -> Vec<String> {
        self.inner.classes().to_vec()
    }

    /// IRIs proved unsatisfiable (⊑ ⊥). Sorted ascending.
    #[getter]
    fn unsatisfiable(&self) -> Vec<String> {
        self.inner
            .unsatisfiable_classes()
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// True iff the whole ontology was flagged inconsistent.
    /// (Set by the Phase-A1 `ABox` consistency check.)
    #[getter]
    fn inconsistent(&self) -> bool {
        self.inner.stats().inconsistent
    }

    /// Number of class pairs and per-class unsat probes that were cut without a
    /// verdict (a deadline, the node cap, the decision-depth limit, a `NoVerdict`
    /// or a tail skip; #574) and took their sound default (unless recorded
    /// subsumptions imply them: see `matrix_closure_added_pairs`). `> 0` means the classification
    /// is a sound under-approximation — no false subsumptions, but real
    /// ones may be missing. `0` when classification ran to completion
    /// (or no timeout was set).
    #[getter]
    fn timed_out_pairs(&self) -> usize {
        self.inner.stats().timed_out_pairs
    }

    /// Of `timed_out_pairs`, the probes cut by the tableau's search-depth limit
    /// rather than by a timeout (#288). A larger `per_pair_timeout_ms` does not
    /// recover these; the unbounded run (`per_pair_timeout_ms=0,
    /// global_timeout_ms=0`) has a far larger limit, but it may not terminate.
    #[getter]
    fn depth_capped_pairs(&self) -> usize {
        self.inner.stats().depth_capped_pairs
    }

    /// #462/#475: of `timed_out_pairs`, probes that ended in `NoVerdict` as an internal
    /// limit, likely a reasoner bug (#449), not a cut: any probe with NO deadline (e.g.
    /// under `per_pair_timeout_ms=0`), and any probe whose deterministic saturation
    /// stalled, budgeted or not. Not every `NoVerdict`: one on a budgeted probe that did
    /// not stall is the routine search-depth cut (`depth_capped_pairs`). 0 when there is
    /// none.
    #[getter]
    fn no_verdict_pairs(&self) -> usize {
        self.inner.stats().no_verdict_pairs
    }

    /// Pairs the main tableau decided after the wedge ran out of time.
    /// On such inputs the result can vary with timing. Diagnostic only.
    #[getter]
    fn recovered_wedge_timeouts(&self) -> usize {
        self.inner.stats().recovered_wedge_timeouts
    }

    /// True iff classification ran to completion — no class pair or per-class
    /// unsat probe was cut (parent rechecks, a deadline, the node cap, the decision-depth limit, a
    /// `NoVerdict` or a tail skip; #574). When `False`, the hierarchy may be missing real
    /// subsumptions (see `timed_out_pairs`); re-classify with
    /// `per_pair_timeout_ms=0, global_deadline_ms=0` for the unbounded result.
    /// `True` does NOT mean no entailment is missing: that is the stronger
    /// `completeness_guaranteed`.
    #[getter]
    fn complete(&self) -> bool {
        let s = self.inner.stats();
        s.timed_out_pairs == 0 && !s.wedge_refire_cut && !s.saturation_inverse_late
    }

    /// True iff the hierarchy is guaranteed complete: no missed subsumptions,
    /// silent or flagged. The same value as the Rust
    /// `Classification::completeness_guaranteed()` and the `classify --json`
    /// field. It holds only on a pure-EL ontology with no timed-out pair, no
    /// `wedge_hierarchy_blind`, no `wedge_abox_blind`, no `tbox_individuals_unseeded`, no
    /// `wedge_clauses_refused`, no
    /// `derived_same_undecided`, no `consistency_undetermined`, no dropped
    /// axiom, no `universal_role_ordinary` (#543), no `data_case_split_risk` (#589) and no
    /// `unread_fillers_undecided`.
    /// `False` means completeness is not guaranteed, not that the hierarchy is
    /// incomplete.
    #[getter]
    fn completeness_guaranteed(&self) -> bool {
        self.inner.completeness_guaranteed()
    }

    /// #538: `(axioms, vacuous)`: n-ary axioms that repeated an operand, and those of
    /// them left with one operand. The operands are a set (OWL 2 Structural
    /// Specification §2.1), so `DisjointClasses(:C :C)` says nothing and
    /// `DifferentIndividuals(:a :a :b)` says only `a ≠ b`. Not a give-up; the same
    /// counts as in the `classify --json` field `collapsed_operands`. A repeated class in
    /// `DisjointClasses` or `DisjointUnion` makes `completeness_guaranteed` false, since
    /// some reasoners read it as empty (#775).
    #[getter]
    fn collapsed_operands(&self) -> (u64, u64) {
        let c = self.inner.stats().collapsed_operands;
        (c.axioms, c.vacuous)
    }

    /// True iff the global deadline ran out during preparation (EL saturation
    /// or building the prepared ontology), so only a partial saturation closure
    /// is reported and consistency was not fully checked (#162). Implies
    /// `complete is False`. Can fire at the default settings; with
    /// `RUSTDL_HARD_GLOBAL_DEADLINE=1` the closure may also be empty.
    #[getter]
    fn prep_timed_out(&self) -> bool {
        self.inner.stats().prep_timed_out
    }

    /// True iff, with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the global deadline ran
    /// out during conversion, so only part of the ontology was read (#162).
    /// Axioms past the cut were neither reasoned over nor counted by
    /// `dropped_axioms`, and classes they declare may be missing. Implies
    /// `prep_timed_out` (and so `complete is False`). Never set in the default
    /// mode, where conversion always finishes.
    #[getter]
    fn conversion_timed_out(&self) -> bool {
        self.inner.stats().conversion_timed_out
    }

    /// True iff the inconsistency pre-check reached no verdict: a route gave
    /// up, or was skipped because the global deadline had run out (#162), or
    /// classify's consistency probe was admitted and gave up (#446).
    /// `inconsistent is False` then means "no clash found", not "proven
    /// consistent", and the hierarchy may miss entailments.
    #[getter]
    fn consistency_undetermined(&self) -> bool {
        let st = self.inner.stats();
        st.consistency_undetermined && !st.inconsistent
    }

    /// #597: the axioms conversion could not represent and dropped (kind → count);
    /// empty when none. The hierarchy is computed over the weaker ontology: every
    /// reported subsumption holds, but one may be missing. Voids
    /// `completeness_guaranteed`; `classify` emits `DroppedAxiomsWarning`. Reported
    /// even when the ontology is proved inconsistent, as the CLI does. #722: a kind
    /// ending in `approximated (string facet → xsd:string)` is an axiom kept weakened.
    #[getter]
    fn dropped(&self) -> std::collections::BTreeMap<String, u64> {
        self.inner.stats().dropped.by_kind().clone()
    }

    /// True iff the ontology uses a universal role (`owl:topObjectProperty`, a
    /// property above it, or `owl:topDataProperty` outside the super-property
    /// position) where its semantics could change the hierarchy (#543). rustdl
    /// treats it as an ordinary property: every reported subsumption holds, but one
    /// may be missing and a class reported satisfiable may be unsatisfiable. Voids
    /// `completeness_guaranteed`; `classify` emits `UniversalRoleWarning`. `False`
    /// when the ontology is proved inconsistent.
    #[getter]
    fn universal_role_ordinary(&self) -> bool {
        let st = self.inner.stats();
        st.universal_role_ordinary && !st.inconsistent
    }

    /// True iff some data range may need reasoning by cases over its values, which
    /// rustdl does not do (#589): a range that is not a single value meets another
    /// range of its datatype without a seeded `⊑` into it. Then `C ⊑ ∃d.{1,2}`,
    /// `hasValue(d,1) ⊑ E` and `hasValue(d,2) ⊑ E` entail `C ⊑ E`, which can be
    /// missed. Every reported subsumption holds, but one may be missing and a class
    /// reported satisfiable may be unsatisfiable. Voids `completeness_guaranteed`;
    /// `classify` emits `DataCaseSplitWarning`. `False` when the ontology is proved
    /// inconsistent.
    #[getter]
    fn data_case_split_risk(&self) -> bool {
        let st = self.inner.stats();
        st.data_case_split_risk && !st.inconsistent
    }

    /// How many axioms restrict a non-simple property (transitive, the result of a
    /// property chain, or above one) outside OWL 2 DL (#692): `Functional`,
    /// `InverseFunctional`, `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` on
    /// one, or `≤n` (`n ≥ 1`), `≥n` (`n ≥ 2`) or `Self` on one. `HermiT` refuses such an
    /// ontology; rustdl reasons with the axioms but the saturator does not merge on such
    /// a functional property, so every reported subsumption holds but one may be
    /// missing. Non-zero voids `completeness_guaranteed`; `classify` emits
    /// `NonSimpleOutOfProfileWarning`.
    #[getter]
    fn nonsimple_out_of_profile(&self) -> usize {
        self.inner.stats().nonsimple_out_of_profile
    }

    /// True iff `inconsistent is False` rests on a consistency-wedge model that no
    /// main-tableau run verified (#429; the #392 fact `is_consistent` warns on).
    /// Not a give-up. If that model is wrong the ontology is inconsistent and every
    /// class is unsatisfiable. `classify` emits `TrustedConsistencyWarning`.
    #[getter]
    fn relies_on_trusted_consistency(&self) -> bool {
        self.inner.stats().relies_on_trusted_consistency
    }

    /// True iff the wedge ran without its role-hierarchy matching (Layer A
    /// off, by flag or above the role-closure cost cap) on an ontology with a
    /// non-trivial role hierarchy (#214). Then entailments needing sub-role,
    /// inverse or symmetric reasoning may be missing even though `complete`
    /// (nothing cut) is `True`.
    #[getter]
    fn wedge_hierarchy_blind(&self) -> bool {
        self.inner.stats().wedge_hierarchy_blind
    }

    /// Distinct check-time string-language products the check budget
    /// (`RUSTDL_STRING_CHECK_WORK`) cut (#722 stage 3b): each is a datatype clash
    /// that may be missing. Non-zero makes `completeness_guaranteed` false; it is not
    /// a cut pair, so `complete` is unaffected.
    #[getter]
    fn string_check_incomplete(&self) -> u64 {
        self.inner.stats().string_check_incomplete
    }

    /// True iff classify trusted a wedge model that touches a nominal while some
    /// `ABox` fact did not apply in it: not given to the classify wedge, or given for
    /// an individual the model does not instantiate (#533). Then a subsumption
    /// or an unsatisfiable class that depends on an individual's facts may be
    /// missing even though `complete` (nothing cut) is `True`. Near-universal on
    /// input with both a nominal and an `ABox`.
    #[getter]
    fn wedge_abox_blind(&self) -> bool {
        self.inner.stats().wedge_abox_blind
    }

    /// True iff some classify probe did not instantiate an individual named in a
    /// `TBox` nominal that has no `ABox` fact (#608): `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS`
    /// is off, the default. Every named individual exists in every model, so a
    /// subsumption or an unsatisfiable class that follows from what the `TBox`
    /// says about it may be missing even though `complete` (nothing cut) is
    /// `True`.
    #[getter]
    fn tbox_individuals_unseeded(&self) -> bool {
        self.inner.stats().tbox_individuals_unseeded
    }

    /// How many clauses the wedge cannot match (#353). A refused clause never
    /// fires, so entailments that need it may be missing even though `complete`
    /// (nothing cut) is `True`. 0 when there is no wedge.
    #[getter]
    fn wedge_clauses_refused(&self) -> usize {
        self.inner.stats().wedge_clauses_refused
    }

    /// The classify wedge clausifier's deferral events (#600): encodings of the
    /// input's axioms it skipped, so the wedge never sees them and entailments that
    /// need them may be missing. One axiom can count more than once. 0 when there is
    /// no wedge.
    #[getter]
    fn wedge_clauses_deferred(&self) -> usize {
        self.inner.stats().wedge_clauses_deferred
    }

    /// Class pairs and probes whose verdict rests on the clause set without the
    /// complex `DisjointClasses` / `DisjointUnion` encodings, because the run with
    /// them was cut (#613): entailments they cause may be missing. 0 when the run
    /// with them decided, or the ontology has none.
    #[getter]
    fn complex_disjoint_unverified(&self) -> usize {
        self.inner.stats().complex_disjoint_unverified
    }

    /// How many candidate individual equalities classify did not decide (a probe
    /// was cut by its budget or the deadline, or the probe cap was reached; #354).
    /// Each may be an entailed equality the hierarchy does not use.
    #[getter]
    fn derived_same_undecided(&self) -> usize {
        self.inner.stats().derived_same_undecided
    }

    /// `RUSTDL_UNREAD_ROLES=1` (experimental) and `global_deadline_ms=None` or 0 only:
    /// `(left_out, full_run)`: how many axioms `A ⊑ ∃r.F` were left out because nothing reads
    /// them, and whether a class they refer to was empty, so that the whole ontology was
    /// classified after all. `None` with the flag off, `(0, False)` if nothing was left out.
    #[getter]
    fn unread_existentials(&self) -> Option<(usize, bool)> {
        let stats = self.inner.stats();
        stats.unread.map(|u| (u.left_out, u.full_run))
    }

    /// How many classes in fillers of the axioms left out (`unread_existentials`) were not
    /// proved to have a member. If one is empty all the same, any entailment may be
    /// missing, though every reported one holds. Not a cut, so `complete` is unaffected;
    /// above 0 it makes `completeness_guaranteed` false.
    #[getter]
    fn unread_fillers_undecided(&self) -> usize {
        self.inner.stats().unread_fillers_undecided
    }

    /// How many pairs the transitive closure of the recorded relation added (#448,
    /// `RUSTDL_CLASSIFY_CLOSE_MATRIX`, default on): pairs recorded "not subsumed" (a cut
    /// or a trusted wedge `Sat`) that recorded subsumptions imply, and pairs that follow
    /// from an edge reversed between two singleton classes (#775). Each is sound. It
    /// does not change `complete`. 0 when the closure is off (`=0`).
    #[getter]
    fn matrix_closure_added_pairs(&self) -> usize {
        self.inner.stats().matrix_closure_added_pairs
    }

    /// True iff `sub ⊑ sup` is entailed.
    fn is_subclass(&self, sub: &str, sup: &str) -> bool {
        self.inner.is_subclass(sub, sup)
    }

    /// All classes equivalent to `cls` (including `cls` itself).
    fn equivalent_classes(&self, cls: &str) -> Vec<String> {
        self.inner
            .equivalent_classes(cls)
            .into_iter()
            .map(String::from)
            .collect()
    }

    /// The Hasse-direct super-classes of `cls`. (Direct, not transitive.)
    fn direct_subsumers(&self, cls: &str) -> Vec<String> {
        self.inner
            .direct_subsumers(cls)
            .into_iter()
            .map(String::from)
            .collect()
    }

    fn __repr__(&self) -> String {
        format!(
            "Classification(classes={}, unsatisfiable={}, inconsistent={})",
            self.inner.classes().len(),
            self.inner.unsatisfiable_classes().len(),
            self.inner.stats().inconsistent,
        )
    }
}

/// `rustdl.classify(path)` — classify the ontology at `path`.
/// Format auto-detected from the file extension
/// (`.ofn` | `.owx` | `.owl` | `.rdf` | `.omn`).
#[pyfunction]
#[pyo3(signature = (path, *, per_pair_timeout_ms=100, global_deadline_ms=60000, saturation_only=false))]
pub(crate) fn classify(
    path: &str,
    per_pair_timeout_ms: Option<u64>,
    global_deadline_ms: Option<u64>,
    saturation_only: bool,
) -> PyResult<PyClassification> {
    let ontology = load::load_path(path)?;
    do_classify(
        &ontology,
        per_pair_timeout_ms,
        global_deadline_ms,
        saturation_only,
    )
}

/// `rustdl.classify_bytes(data, format="ofn")` — same but from bytes.
/// `format` is one of `"ofn"`, `"owx"`, `"rdf-xml"`, `"omn"`.
#[pyfunction]
#[pyo3(signature = (data, *, format, per_pair_timeout_ms=100, global_deadline_ms=60000, saturation_only=false))]
pub(crate) fn classify_bytes(
    data: &[u8],
    format: &str,
    per_pair_timeout_ms: Option<u64>,
    global_deadline_ms: Option<u64>,
    saturation_only: bool,
) -> PyResult<PyClassification> {
    let ontology = load::load_bytes(data, format)?;
    do_classify(
        &ontology,
        per_pair_timeout_ms,
        global_deadline_ms,
        saturation_only,
    )
}

fn do_classify(
    ontology: &horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
    per_pair_timeout_ms: Option<u64>,
    global_deadline_ms: Option<u64>,
    saturation_only: bool,
) -> PyResult<PyClassification> {
    use std::time::Duration;
    // Two independent bounds (`0`/`None` disables that one): `per_pair`
    // bounds any single `sub ⊓ ¬sup` pair; the global wall-budget bounds the
    // TOTAL run so it can't grow with the pair count (the backstop against
    // wine-class hangs). Each probe is cut at min(per_pair, remaining global).
    // Cutting is a SOUND under-approximation — no false subsumptions; real
    // ones may be missing (check `.complete` / `.timed_out_pairs`). Both
    // disabled ⇒ unbounded/complete.
    let per_pair = per_pair_timeout_ms
        .filter(|&ms| ms > 0)
        .map(Duration::from_millis);
    let global = global_deadline_ms
        .filter(|&ms| ms > 0)
        .map(Duration::from_millis);
    let inner = if saturation_only {
        owl_dl_reasoner::classify_saturation_only_with_budget(ontology, global)
            .map_err(reason_error_to_py)?
    } else {
        owl_dl_reasoner::classify_with_budget(ontology, per_pair, global)
            .map_err(reason_error_to_py)?
    };
    Ok(PyClassification { inner })
}

/// Register module bindings.
pub(crate) fn register(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyClassification>()?;
    m.add_function(wrap_pyfunction!(classify, m)?)?;
    m.add_function(wrap_pyfunction!(classify_bytes, m)?)?;
    Ok(())
}
