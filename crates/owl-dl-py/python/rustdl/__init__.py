"""
rustdl — sound, performant OWL 2 DL (SROIQ) reasoner.

Python bindings for the rustdl Rust crate. Install via
`pip install rustdl`; import as `import rustdl`. See
https://github.com/MaastrichtU-IDS/rustdl for the full project.
"""

import functools as _functools
import warnings as _warnings

# Native extension built by PyO3 + maturin
from rustdl._native import (
    __version__ as __version__,
    Classification as Classification,
    classify as _classify_native,
    classify_bytes as _classify_bytes_native,
    is_consistent as _is_consistent_native,
    is_class_satisfiable as _is_class_satisfiable_native,
    is_subclass_of as _is_subclass_of_native,
    is_instance_of as _is_instance_of_native,
    instances_of as _instances_of_native,
    realize as _realize_native,
    disjoint_classes as _disjoint_classes_native,
    disjoint_object_properties as _disjoint_object_properties_native,
    disjoint_data_properties as _disjoint_data_properties_native,
    object_property_hierarchy as _object_property_hierarchy_native,
    data_property_hierarchy as _data_property_hierarchy_native,
    same_individuals as _same_individuals_native,
    different_individuals as _different_individuals_native,
    object_property_values as _object_property_values_native,
    data_property_values as _data_property_values_native,
    class_expression_satisfiable as _class_expression_satisfiable_native,
    class_expression_entailed_subclass as _class_expression_entailed_subclass_native,
    class_expression_instances as _class_expression_instances_native,
    dropped_axioms as dropped_axioms,
    universal_role_ordinary as universal_role_ordinary,
    data_case_split_risk as data_case_split_risk,
    consistency_wedge_blocks_reverified as consistency_wedge_blocks_reverified,
    saturation_inverse_cuts as saturation_inverse_cuts,
    saturation_union_cuts as saturation_union_cuts,
    saturation_count_cuts as saturation_count_cuts,
    unencoded_chain_block_sats as unencoded_chain_block_sats,
    conversion_notes as _conversion_notes_native,
    _take_conversion_notes as _take_conversion_notes,
    RustdlError as RustdlError,
    ParseError as ParseError,
    UnsupportedAxiomError as UnsupportedAxiomError,
    UnknownClassError as UnknownClassError,
    materialize_inferred_subclass_axioms as _materialize_inferred_subclass_axioms_native,
    materialize_inferred_class_assertions as _materialize_inferred_class_assertions_native,
    materialize_inferred_property_assertions as _materialize_inferred_property_assertions_native,
    materialize_inferred_data_property_assertions as _materialize_inferred_data_property_assertions_native,
    materialize_inferred_subobjectproperty_axioms as _materialize_inferred_subobjectproperty_axioms_native,
    materialize_inferred_subdataproperty_axioms as _materialize_inferred_subdataproperty_axioms_native,
    materialize_existential_successors as _materialize_existential_successors_native,
    justify as _justify_native,
    justify_all as _justify_all_native,
    diagnose as _diagnose_native,
    repair as _repair_native,
    render_manchester as render_manchester,
    prepare as prepare,
    prepare_bytes as prepare_bytes,
    PreparedOntology as PreparedOntology,
)

from ._results import (
    ClassExpressionInstances as ClassExpressionInstances,
    ClassExpressionVerdict as ClassExpressionVerdict,
    Diagnosis as Diagnosis,
    Root as Root,
    Derived as Derived,
    Inconsistency as Inconsistency,
    Justifications as Justifications,
)

from . import examples as examples


def _watch_chain_blocks(native, name):
    """#674: wrap a native query so that, when the call added to the process-global
    `unencoded_chain_block_sats` (#712), it emits `CompletenessNotGuaranteedWarning`. Such a
    main-tableau model rested on a pair block in a context whose role chains the #671
    encoding did not cover, so it is not proven: a "satisfiable", a "not entailed", a
    missing instance or a "consistent" may be a miss. The count is a delta around the
    call; a query running concurrently on another thread can add to it (an
    over-report, never an under-report)."""

    @_functools.wraps(native)
    def watched(*args, **kwargs):
        before = unencoded_chain_block_sats()
        result = native(*args, **kwargs)
        n = unencoded_chain_block_sats() - before
        if n > 0:
            _warnings.warn(
                f"{name}: {n} main-tableau model(s) rested on a pair block in a "
                "context whose role chains the #671 encoding did not cover (#712); "
                "such a model is not proven, so a negative answer (satisfiable, not "
                "entailed, not an instance) or a \"consistent\" may be a miss. See "
                "docs/known-limitations/tableau-blocking-outside-regime.md.",
                CompletenessNotGuaranteedWarning,
                stacklevel=3,
            )
        return result

    # #674: pinned by tests/python/test_unencoded_chain_blocks.py, so a native the
    # rebinding block below misses is caught.
    watched._rustdl_watches_chain_blocks = True
    return watched


# #674: every per-query native is rebound here, before any wrapper below captures it
# (`_structural`, `_structural_decided`), and reports a #712 count through
# CompletenessNotGuaranteedWarning. tests/python/test_unencoded_chain_blocks.py pins the
# set: every `_*_native` is either watched or listed as exempt there.
_is_consistent_native = _watch_chain_blocks(_is_consistent_native, "is_consistent")
_is_class_satisfiable_native = _watch_chain_blocks(_is_class_satisfiable_native, "is_class_satisfiable")
_is_subclass_of_native = _watch_chain_blocks(_is_subclass_of_native, "is_subclass_of")
_is_instance_of_native = _watch_chain_blocks(_is_instance_of_native, "is_instance_of")
_instances_of_native = _watch_chain_blocks(_instances_of_native, "instances_of")
_realize_native = _watch_chain_blocks(_realize_native, "realize")
_disjoint_classes_native = _watch_chain_blocks(_disjoint_classes_native, "disjoint_classes")
_disjoint_object_properties_native = _watch_chain_blocks(_disjoint_object_properties_native, "disjoint_object_properties")
_disjoint_data_properties_native = _watch_chain_blocks(_disjoint_data_properties_native, "disjoint_data_properties")
_object_property_hierarchy_native = _watch_chain_blocks(_object_property_hierarchy_native, "object_property_hierarchy")
_data_property_hierarchy_native = _watch_chain_blocks(_data_property_hierarchy_native, "data_property_hierarchy")
_same_individuals_native = _watch_chain_blocks(_same_individuals_native, "same_individuals")
_different_individuals_native = _watch_chain_blocks(_different_individuals_native, "different_individuals")
_object_property_values_native = _watch_chain_blocks(_object_property_values_native, "object_property_values")
_data_property_values_native = _watch_chain_blocks(_data_property_values_native, "data_property_values")
_class_expression_satisfiable_native = _watch_chain_blocks(_class_expression_satisfiable_native, "class_expression_satisfiable")
_class_expression_entailed_subclass_native = _watch_chain_blocks(_class_expression_entailed_subclass_native, "class_expression_entailed_subclass")
_class_expression_instances_native = _watch_chain_blocks(_class_expression_instances_native, "class_expression_instances")
_materialize_inferred_class_assertions_native = _watch_chain_blocks(_materialize_inferred_class_assertions_native, "materialize_inferred_class_assertions")
_materialize_inferred_property_assertions_native = _watch_chain_blocks(_materialize_inferred_property_assertions_native, "materialize_inferred_property_assertions")
_materialize_inferred_data_property_assertions_native = _watch_chain_blocks(_materialize_inferred_data_property_assertions_native, "materialize_inferred_data_property_assertions")
_materialize_existential_successors_native = _watch_chain_blocks(_materialize_existential_successors_native, "materialize_existential_successors")
_materialize_inferred_subobjectproperty_axioms_native = _watch_chain_blocks(_materialize_inferred_subobjectproperty_axioms_native, "materialize_inferred_subobjectproperty_axioms")
_materialize_inferred_subdataproperty_axioms_native = _watch_chain_blocks(_materialize_inferred_subdataproperty_axioms_native, "materialize_inferred_subdataproperty_axioms")


def _subclasses_of(self: "Classification", cls: str) -> list[str]:
    """All classes D in the ontology with D ⊑ cls (reflexive + proper).

    Pure-Python helper. O(N) over Classification.classes per call.
    """
    return [d for d in self.classes if self.is_subclass(d, cls)]


def _superclasses_of(self: "Classification", cls: str) -> list[str]:
    """All classes D in the ontology with cls ⊑ D (reflexive + proper).

    Pure-Python helper. O(N) over Classification.classes per call.
    """
    return [d for d in self.classes if self.is_subclass(cls, d)]


# Bind onto the PyO3 class so the API is symmetric:
# `result.subclasses_of(...)` lives next to `result.is_subclass(...)`.
Classification.subclasses_of = _subclasses_of  # type: ignore[attr-defined]
Classification.superclasses_of = _superclasses_of  # type: ignore[attr-defined]


class IncompleteClassificationWarning(UserWarning):
    """Raised when the returned hierarchy may be missing real subsumptions.
    It is still a sound under-approximation (no false subsumptions). The
    causes, each with its own remedy:

    * a class pair or probe was cut (`result.complete is False`): a time
      budget or the node cap; pass `per_pair_timeout_ms=0, global_timeout_ms=0`
      for the unbounded result;
    * a probe hit the tableau's search-depth limit
      (`result.depth_capped_pairs > 0`, #288): a larger `per_pair_timeout_ms`
      does not help; the unbounded run has a far larger limit but may not terminate;
    * the global budget ran out during preparation
      (`result.prep_timed_out is True`): only a partial saturation closure is
      reported; give a larger `global_timeout_ms`, or `0` for no budget. With
      `RUSTDL_HARD_GLOBAL_DEADLINE=1` the cut can come earlier, during
      conversion (`result.conversion_timed_out is True`), and then only part
      of the ontology was read;
    * the wedge ran without role-hierarchy matching
      (`result.wedge_hierarchy_blind is True`): Layer A was off, by
      `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` or because the role closure exceeded
      `RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE`; raising that cap trades
      time for the missing entailments;
    * the classify wedge trusted models that touch a nominal while some ABox
      fact did not apply in them (`result.wedge_abox_blind is True`, #533);
      `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` decides those classes on the main
      tableau;
    * classify's probes did not instantiate some individual named in a TBox
      nominal that has no ABox fact (`result.tbox_individuals_unseeded is True`,
      #608);
      `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS=1` seeds them;
    * the wedge cannot match some clauses' bodies
      (`result.wedge_clauses_refused > 0`): those clauses never fire (#353);
    * the wedge's clausifier deferred some encodings
      (`result.wedge_clauses_deferred > 0`): the wedge never sees them (#600);
    * candidate individual equalities went undecided
      (`result.derived_same_undecided > 0`): a probe was cut or capped (#354);
    * `RUSTDL_UNREAD_ROLES=1` left out axioms whose fillers were not all proved to have a
      member (`result.unread_fillers_undecided > 0`);
    * a probe ended without a verdict on an internal limit
      (`result.no_verdict_pairs > 0`, #462): a probe with no deadline, or
      one whose saturation stalled (#475); likely a reasoner bug (#449),
      please report the input.

    `result.consistency_undetermined` is reported but not warned about, matching
    the CLI, which notes it only in the banner.

    Silence with the standard `warnings` module."""


def _warn_if_incomplete(result: "Classification") -> "Classification":
    n = result.timed_out_pairs
    if result.conversion_timed_out:
        # #162: a cut conversion is also a cut preparation, counted as one
        # timed-out "pair"; name the earlier cut, matching the CLI.
        n = max(n - 1, 0)
        _warnings.warn(
            "the global budget ran out during conversion "
            "(RUSTDL_HARD_GLOBAL_DEADLINE=1), so only part of the ontology was "
            "read. Axioms past the cut were neither reasoned over nor counted as "
            "dropped, and consistency was not checked. It is still sound (no "
            "false subsumptions); check result.conversion_timed_out.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    elif result.prep_timed_out:
        # #162: the cut preparation is counted as one timed-out "pair" so that
        # `complete` reads False; report it as what it is (#228 review).
        n = max(n - 1, 0)
        _warnings.warn(
            "the global budget ran out during preparation, so only a partial "
            "saturation closure is reported and consistency was not fully "
            "checked. It is still sound (no false subsumptions); check "
            "result.prep_timed_out.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    # #462: probes with no deadline that ended in NoVerdict are timed-out pairs
    # too, but no budget cut them: name them, as the CLI does.
    v = min(getattr(result, "no_verdict_pairs", 0), n)
    n -= v
    if v:
        _warnings.warn(
            f"{v} probe(s) with no deadline ended without a verdict (NoVerdict) "
            "and were left undecided. This is likely a reasoner bug; please "
            "report the input. The classification is still sound (no false "
            "subsumptions). Check result.no_verdict_pairs.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    # #288: probes cut by the tableau's search-depth limit did not exceed a
    # timeout; name them separately. With none, the warning is unchanged.
    d = min(result.depth_capped_pairs, n)
    n -= d
    if d:
        _warnings.warn(
            f"{d} probe(s) hit the tableau's search-depth limit and were left "
            "undecided — this classification may be missing real subsumptions. "
            "It is still sound (no false subsumptions). A larger "
            "per_pair_timeout_ms does not recover these; per_pair_timeout_ms=0, "
            "global_timeout_ms=0 has a far larger limit, but may not terminate. "
            "Check result.complete / result.depth_capped_pairs.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if n:
        _warnings.warn(
            f"{n} class pair(s) exceeded the timeout and were recorded as "
            "'not subsumed'"
            + (
                f" ({result.matrix_closure_added_pairs} pair(s) implied by recorded "
                "subsumptions were added back by the transitive closure, #448)"
                if getattr(result, "matrix_closure_added_pairs", 0)
                else ""
            )
            + " — this classification may be missing real subsumptions. "
            "It is still sound (no false subsumptions). Pass per_pair_timeout_ms=0, "
            "global_timeout_ms=0 for the complete (unbounded) result, or check "
            "result.complete / result.timed_out_pairs.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.wedge_hierarchy_blind:
        # #214: the wedge ran without its role-hierarchy matching (Layer A off),
        # so completeness is not guaranteed even with no timeout.
        _warnings.warn(
            "the classification ran without role-hierarchy matching (Layer A is "
            "off: RUSTDL_CLASSIFY_ROLE_HIERARCHY=0, or the role closure exceeded "
            "RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE), so entailments that need "
            "sub-role, inverse or symmetric reasoning may be missing. It is still "
            "sound (no false subsumptions); check result.wedge_hierarchy_blind."
            + (
                " The main tableau decided pairs after the wedge ran out of time. "
                "The result can vary between runs."
                if result.recovered_wedge_timeouts > 0
                else ""
            ),
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.wedge_abox_blind:
        # #533: a trusted wedge model touched a nominal while some ABox fact did not
        # apply in it, so completeness is not guaranteed.
        _warnings.warn(
            "the classification trusted wedge models that touch a nominal while some "
            "ABox fact did not apply in them, so a subsumption or an unsatisfiable class that "
            "depends on an individual's facts may be missing. It is still sound (no "
            "false subsumptions); check result.wedge_abox_blind. "
            "RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1 decides those classes on the main "
            "tableau, at a time cost.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.tbox_individuals_unseeded:
        # #608: classify's probes left a TBox-only individual out, so completeness
        # is not guaranteed.
        _warnings.warn(
            "the classification's probes did not instantiate some individual named "
            "in TBox nominals, so a subsumption or an unsatisfiable class that "
            "follows from what the TBox says about it may be missing. It is still "
            "sound (no false subsumptions); check result.tbox_individuals_unseeded. "
            "RUSTDL_CLASSIFY_TBOX_INDIVIDUALS=1 seeds those individuals, at a time cost.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.wedge_clauses_refused:
        # #353: refused clauses never fire, so completeness is not guaranteed even
        # with no timeout.
        _warnings.warn(
            f"the wedge cannot match the body of {result.wedge_clauses_refused} "
            "clause(s), so they never fire and entailments that need them may be "
            "missing. It is still sound (no false subsumptions); check "
            "result.wedge_clauses_refused.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.wedge_clauses_deferred:
        # #600: deferred encodings are never seen by the wedge, so completeness is
        # not guaranteed even with no timeout.
        _warnings.warn(
            f"the wedge's clausifier skipped {result.wedge_clauses_deferred} "
            "encoding(s) of the input's axioms, so entailments that need them may "
            "be missing. It is still sound (no false subsumptions); check "
            "result.wedge_clauses_deferred.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.complex_disjoint_unverified:
        # #613: verdicts that rest on the run without the complex-disjointness
        # encodings, because the run with them was cut.
        _warnings.warn(
            f"{result.complex_disjoint_unverified} verdict(s) rest on a run without "
            "the complex DisjointClasses / DisjointUnion encodings, because the run "
            "with them was cut (#613), so entailments they cause may be missing. It "
            "is still sound (no false subsumptions); check "
            "result.complex_disjoint_unverified.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.derived_same_undecided:
        # #354: equalities the KB may force were not decided, so the hierarchy may
        # be missing what they entail, with no timeout on any class pair.
        _warnings.warn(
            f"{result.derived_same_undecided} candidate individual equalit(ies) were "
            "not decided (budget or probe cap), so entailments that need them may "
            "be missing. It is still sound (no false subsumptions); check "
            "result.derived_same_undecided.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    if result.unread_fillers_undecided:
        _warnings.warn(
            f"RUSTDL_UNREAD_ROLES=1 left out {result.unread_existentials[0]} axiom(s) that "
            "matter only if a class they refer to is empty, and for "
            f"{result.unread_fillers_undecided} such class(es) it is not proved that they are "
            "not, so entailments may be missing. It is still sound (no false subsumptions); "
            "check result.unread_fillers_undecided.",
            IncompleteClassificationWarning,
            stacklevel=3,
        )
    return result


class IncompleteQueryWarning(UserWarning):
    """Raised by the budgeted inferred queries (`disjoint_classes`,
    `same_individuals`, `different_individuals`, `object_property_values`)
    when the reasoner's per-pair budget/probe was exhausted, or (#579) the
    answer's completeness claim does not hold because conversion dropped an axiom
    (`disjoint_classes`, `same_individuals`, `object_property_values`), so the
    returned list is a sound under-approximation (no false pairs/groups/triples, but
    real ones may be missing). Mirrors `IncompleteClassificationWarning`'s
    convention for `classify`.

    Also raised by the explanation calls (`justify`, `justify_all`, `repair`,
    `diagnose`, `debug`, and `PreparedOntology.justify` / `justify_all`) when a
    reasoner check under them gave up (#396): an empty result then means
    "unknown", not "not entailed"; a justification returned still entails but
    may not be minimal; justifications or repairs may be missing. Every repair
    returned is still verified.

    #510: when an instance probe was cut by the tableau's decision-depth limit
    (`is_instance_of`, `instances_of`, `class_expression_instances`, `realize`, the
    two realize-backed `materialize_*` calls, and the explanation calls' instance
    checks), the message says so: a longer `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or a
    larger node cap does not help there, and `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` (the
    deadline-free probe, with no time limit) may. When a deadline or the node cap cut
    an `is_instance_of` probe after it had hit that limit (#510 C: early abandon off,
    or a loaded host), the message says both remedies may help.

    Silence with the standard `warnings` module."""


def _warn_if_query_incomplete(name: str, incomplete: bool) -> None:
    if incomplete:
        _warnings.warn(
            f"{name} result may be incomplete (a budget cut, a fragment limit, or "
            "axioms conversion dropped) — "
            "sound under-approximation: no false entries, but real ones may be "
            "missing.",
            IncompleteQueryWarning,
            stacklevel=3,
        )


# #510: the advice for a probe cut by the tableau's decision-depth limit, as the CLI
# gives it. A larger budget does not help: the bounded probe searches to the same depth
# whatever its deadline or node cap.
_DEPTH_CUT_ADVICE = (
    "A longer RUSTDL_REALIZE_PAIR_TIMEOUT_MS or a larger node cap does not help with "
    "that; RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 runs the deadline-free probe, which "
    "searches much deeper (with no time limit)."
)

# #510: the calls that run `realize`, whose classification step the same setting unbounds.
_RUNS_REALIZE = frozenset(
    {"realize", "materialize_inferred_class_assertions", "materialize_existential_successors"}
)


def _depth_cut_advice(name: str) -> str:
    if name in _RUNS_REALIZE:
        return (
            _DEPTH_CUT_ADVICE + " Here it also takes the deadline off realize's "
            "classification step, which can then run much longer."
        )
    return _DEPTH_CUT_ADVICE


def _warn_if_list_incomplete(
    name: str, incomplete: bool, no_verdict: bool, depth_capped: bool = False
) -> None:
    _warn_if_list_incomplete_at(name, incomplete, no_verdict, stacklevel=4, depth_capped=depth_capped)


def _warn_if_list_incomplete_at(
    name: str, incomplete: bool, no_verdict: bool, stacklevel: int, depth_capped: bool = False
) -> None:
    # #493: a cut that was a likely-bug NoVerdict (#449) gets that text, not the budget
    # one; the result is still returned (it used to raise).
    if no_verdict:
        _warnings.warn(
            f"{name}: a probe ended without a verdict on an internal limit (NoVerdict): "
            "a probe with no deadline, or one whose saturation stalled. This is likely "
            "a reasoner bug (#449); please report the input. The result is a sound "
            "under-approximation: no false entries, but real ones may be missing.",
            IncompleteQueryWarning,
            stacklevel=stacklevel,
        )
    elif incomplete and depth_capped:
        # #510: at least one probe (OR-ed over the list) hit the depth limit; others
        # may have been cut by a budget, so the budget sentence stays.
        _warnings.warn(
            f"{name}: at least one probe hit the tableau's decision-depth limit, so the "
            "result may be incomplete — sound under-approximation: no false entries, but "
            f"real ones may be missing. {_depth_cut_advice(name)} Other probes may have "
            "been cut by a budget (deadline or node cap).",
            IncompleteQueryWarning,
            stacklevel=stacklevel,
        )
    else:
        _warn_if_query_incomplete_at(name, incomplete, stacklevel=stacklevel + 1)


def _warn_if_answer_no_verdict(
    name: str,
    incomplete: bool,
    no_verdict: bool,
    depth_capped: bool = False,
    depth_cap_hit: bool = False,
) -> None:
    # #493: for a yes/no answer, a `no_verdict` without `incomplete` is the #369 lazy
    # consistency check's own probe stalling AFTER the answer was decided: the answer
    # stands, only the KB's consistency is open. With `incomplete` it is the probe's own
    # give-up, reported as for the lists.
    if no_verdict and not incomplete:
        _warnings.warn(
            f"{name}: the answer stands, but the consistency check's own probe ended "
            "without a verdict on an internal limit (NoVerdict). This is likely a "
            "reasoner bug (#449); please report the input.",
            IncompleteQueryWarning,
            stacklevel=3,
        )
    elif incomplete and depth_capped and not no_verdict:
        # #510: the one probe of a yes/no answer hit the depth limit.
        _warnings.warn(
            f"{name}: the probe hit the tableau's decision-depth limit, so the False is "
            f"not a refutation. {_DEPTH_CUT_ADVICE}",
            IncompleteQueryWarning,
            stacklevel=3,
        )
    elif incomplete and depth_cap_hit and not no_verdict:
        # #510 (C): a budget cut the probe after it had hit the depth limit, so both
        # remedies may help.
        _warnings.warn(
            f"{name}: the probe was cut by a budget (deadline or node cap) after it had "
            "hit the tableau's decision-depth limit, so the False is not a refutation. "
            "RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 (the deadline-free probe, which searches "
            "much deeper, with no time limit) may help as well as a larger "
            "RUSTDL_REALIZE_PAIR_TIMEOUT_MS or node cap.",
            IncompleteQueryWarning,
            stacklevel=3,
        )
    else:
        _warn_if_list_incomplete_at(name, incomplete, no_verdict, stacklevel=4)


def _warn_if_query_incomplete_at(name: str, incomplete: bool, stacklevel: int) -> None:
    if incomplete:
        _warnings.warn(
            f"{name} result may be incomplete (a budget cut, a fragment limit, or "
            "axioms conversion dropped) — "
            "sound under-approximation: no false entries, but real ones may be "
            "missing.",
            IncompleteQueryWarning,
            stacklevel=stacklevel,
        )


def _warn_if_explanation_incomplete(name: str, incomplete: bool, depth_capped: bool = False) -> None:
    if incomplete and depth_capped:
        # #510: an instance check (the one oracle check with a deadline) hit the
        # decision-depth limit.
        _warnings.warn(
            f"{name}: a reasoner check gave up; at least one instance check hit the "
            "tableau's decision-depth limit. An empty result means unknown, not 'not "
            "entailed'; justifications returned still entail but may not be minimal, and "
            f"justifications or repairs may be missing. {_DEPTH_CUT_ADVICE}",
            IncompleteQueryWarning,
            stacklevel=3,
        )
    elif incomplete:
        _warnings.warn(
            f"{name}: a reasoner check gave up (node cap, RUSTDL_MAX_NODES; for a data "
            "property query also values that need reasoning by cases, #917; or an axiom "
            "that conversion drops beside the query's own axioms), so an "
            "empty result means unknown, not 'not entailed'; justifications "
            "returned still entail but may not be minimal, and justifications or "
            "repairs may be missing. An instance check can also give up on its "
            "RUSTDL_REALIZE_PAIR_TIMEOUT_MS deadline (default 750; 0 = unbounded).",
            IncompleteQueryWarning,
            stacklevel=3,
        )


class MinimalityNotGuaranteedWarning(UserWarning):
    """A justification is not guaranteed minimal (#625): it entails the query, but a
    smaller subset may too. Emitted by `justify`, `justify_all` (one warning per call,
    naming the justifications), their `*_result` forms, the `PreparedOntology` forms
    and `debug` (once), when the ontology is outside the EL/Horn fragment (where no
    minimality is guaranteed) or the search ran on the saturation-only consistency
    oracle (#584, an `inconsistent` query whose clash the `ABox` saturator finds;
    `RUSTDL_JUSTIFY_SAT_ORACLE=0` turns it off). For `justify_all` it also says the
    enumeration may miss a justification. A subset probe that gave up is
    `IncompleteQueryWarning`'s and is not repeated here. The `*_result` forms carry
    the per-justification `minimal` flags.

    New in #625, so these functions now warn where they used to be silent: on most
    ontologies outside EL/Horn, every non-empty answer warns, as the CLI's
    "minimality NOT guaranteed" note does. Under `-W error` they raise;
    `warnings.filterwarnings("ignore", category=rustdl.MinimalityNotGuaranteedWarning)`
    restores the old behaviour."""


def _justifications(native: dict) -> Justifications:
    return Justifications(
        justifications=tuple(tuple(j) for j in native["justifications"]),
        minimal=tuple(native["minimal"]),
        enumeration_complete=native["enumeration_complete"],
        incomplete=native["incomplete"],
        relies_on_trusted_consistency=native["relies_on_trusted_consistency"],
        depth_capped=native["depth_capped"],
        data_values_undecided=native["data_values_undecided"],
        probe_dropped=tuple(sorted(native["probe_dropped"].items())),
        saturation_oracle=native["saturation_oracle"],
        in_fragment=native["in_fragment"],
    )


def _minimality_causes(r: Justifications) -> list:
    """The causes `MinimalityNotGuaranteedWarning` names (a give-up is
    `IncompleteQueryWarning`'s)."""
    causes = []
    if r.saturation_oracle:
        causes.append("the search ran on the saturation-only consistency oracle (#584)")
    if not r.in_fragment:
        causes.append("the ontology is outside the EL/Horn fragment")
    return causes


def _warn_if_not_minimal(name: str, r: Justifications, every: bool, stacklevel: int) -> None:
    """#625: one warning per call. `every`: a `justify_all` form (names the
    justifications, and says the enumeration may miss one)."""
    unguaranteed = [i for i, m in enumerate(r.minimal) if not m]
    causes = _minimality_causes(r)
    if not unguaranteed or not causes:
        return
    which = (
        "justification(s) " + ", ".join(str(i) for i in unguaranteed)
        if every
        else "the justification"
    )
    tail = ", and a justification may be missing from the enumeration" if every else ""
    _warnings.warn(
        f"{name}: minimality is not guaranteed for {which} ({'; '.join(causes)}): each "
        f"still entails the query, but a smaller subset may too{tail} "
        "(see MinimalityNotGuaranteedWarning).",
        MinimalityNotGuaranteedWarning,
        stacklevel=stacklevel,
    )


def _first(r: Justifications) -> list:
    return list(r.justifications[0]) if r.justifications else []


def justify_result(path, query):
    """`justify` as a `Justifications` result (#625): the justification (at most
    one) with its `minimal` flag and the search's signals. Emits the same warnings
    as `justify`."""
    r = _justifications(_justify_native(path, query))
    _warn_if_explanation_incomplete("justify_result", r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted("justify_result", r.relies_on_trusted_consistency)
    _warn_if_not_minimal("justify_result", r, every=False, stacklevel=4)
    return r


def justify(path, query):
    """One justification (Manchester axioms) for `query` (CLI-style tokens, e.g.
    ["unsat", c] / ["subclass", s, t] / ["inconsistent"]): a set of axioms that
    entails it, minimal when the ontology is EL or Horn and nothing below gave up
    (#625; `justify_result` returns the flag). Empty if not entailed. Emits
    `IncompleteQueryWarning` when a reasoner check gave up: an empty list then
    means unknown, and a justification may not be minimal. Emits
    `TrustedConsistencyWarning` (#429) when a check answered "not entailed" on the
    consistency wedge's model alone: an empty list may then be wrong, and a
    justification may not be minimal. Emits `MinimalityNotGuaranteedWarning` when
    minimality is not guaranteed for another reason."""
    r = _justifications(_justify_native(path, query))
    _warn_if_explanation_incomplete("justify", r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted("justify", r.relies_on_trusted_consistency)
    _warn_if_not_minimal("justify", r, every=False, stacklevel=4)
    return _first(r)


def justify_all_result(path, query, max=10):
    """`justify_all` as a `Justifications` result (#625): up to `max`
    justifications, one `minimal` flag each, and `enumeration_complete`. Emits the
    same warnings as `justify_all`."""
    r = _justifications(_justify_all_native(path, query, max))
    _warn_if_explanation_incomplete("justify_all_result", r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted("justify_all_result", r.relies_on_trusted_consistency)
    _warn_if_not_minimal("justify_all_result", r, every=True, stacklevel=4)
    return r


def justify_all(path, query, max=10):
    """Up to `max` justifications for `query`, each a set of axioms that entails it
    (minimal under the conditions `justify` states; `justify_all_result` returns the
    flags and whether the enumeration is complete). Emits `IncompleteQueryWarning`
    when a reasoner check gave up (see `justify`; some justifications may also be
    missing), and `MinimalityNotGuaranteedWarning` (#625)."""
    r = _justifications(_justify_all_native(path, query, max))
    _warn_if_explanation_incomplete("justify_all", r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted("justify_all", r.relies_on_trusted_consistency)
    _warn_if_not_minimal("justify_all", r, every=True, stacklevel=4)
    return [list(j) for j in r.justifications]


class CompletenessNotGuaranteedWarning(UserWarning):
    """Emitted by `diagnose` and `debug` (#752) when the ontology is consistent and its
    list of unsatisfiable classes is not guaranteed complete: the classification under
    it trusts the hypertableau's `Sat`, which is not validated as a model (#661, #674),
    or the input is outside the fragment (pure EL, nothing cut, dropped or trusted)
    where rustdl's answer is proven complete. Every class returned is unsatisfiable;
    one not returned may be too. `classify(path).completeness_guaranteed` reports the
    same signal. Not an `IncompleteQueryWarning`: nothing was cut.

    #674: also emitted by every per-query function (`is_consistent`,
    `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`, `instances_of`,
    `class_expression_*`, `realize`, the hierarchy, disjointness, property-value and
    `materialize_*` calls except `materialize_inferred_subclass_axioms`; 24 in all, listed
    in `tests/python/test_unencoded_chain_blocks.py`) when the call added to `unencoded_chain_block_sats()`
    (#712): a main-tableau model rested on a pair block in a context whose role chains
    the #671 encoding did not cover. The model is not proven, so a "satisfiable", a
    "not entailed", a missing instance or a "consistent" may be a miss.

    Silence with the standard `warnings` module."""


def diagnose(path):
    """(consistent, root_unsat_iris, [(derived_iri, [root_iri, ...]), ...]).
    Emits `IncompleteQueryWarning` when a reasoner check under it gave up: a
    class's unsatisfiability check (unsatisfiable classes may be missing), or
    the consistency check of an all-classes-unsatisfiable ontology
    (`consistent` is not witnessed). Emits `TrustedConsistencyWarning` (#429)
    when `consistent` rests on the consistency wedge's model alone, and
    `CompletenessNotGuaranteedWarning` (#752) when the list of unsatisfiable
    classes is not guaranteed complete."""
    (
        consistent, roots, derived, incomplete, trusted, cd_unverified,
        may_be_incomplete, trusted_sat_refutations, chain_sats,
    ) = _diagnose_native(path)
    _warn_if_trusted_wedge_consistency("diagnose", trusted)
    if may_be_incomplete:
        _warnings.warn(
            "diagnose: the list of unsatisfiable classes is not guaranteed complete "
            f"(trusted-Sat refutations: {trusted_sat_refutations}, unencoded-chain block "
            f"Sats: {chain_sats}; #752): an unsatisfiable class may be missing. Every "
            "class returned is unsatisfiable (see CompletenessNotGuaranteedWarning).",
            CompletenessNotGuaranteedWarning,
            stacklevel=2,
        )
    _warn_if_complex_disjoint_unverified("diagnose", cd_unverified)
    if incomplete:
        _warnings.warn(
            "diagnose: a reasoner check gave up (node cap, RUSTDL_MAX_NODES, or a wrong "
            "hypertableau model that was not decided again within its limits, #896): "
            "unsatisfiable classes may be missing, or, if every class is "
            "unsatisfiable, `consistent` is not witnessed and the ontology may be "
            "inconsistent.",
            IncompleteQueryWarning,
            stacklevel=2,
        )
    return consistent, roots, derived


def repair(path, query, max=10):
    """Minimal axiom-removal sets (Manchester) that break `query`, each verified.
    Emits `IncompleteQueryWarning` when a reasoner check gave up: an empty list
    may then mean unknown, and repairs may be missing. Emits
    `TrustedConsistencyWarning` (#429) when a check answered "not entailed" on
    the consistency wedge's model alone: a repair may then break the query only
    if that model is right. Emits `DataCaseSplitWarning` with the numbers of the
    repairs that are not certain: what they leave may still entail `query` by
    reasoning by cases over data values, which rustdl does not do."""
    repairs, incomplete, trusted, depth_capped, uncertain = _repair_native(path, query, max)
    _warn_if_explanation_incomplete("repair", incomplete, depth_capped)
    _warn_if_oracle_trusted("repair", trusted)
    if uncertain:
        _warnings.warn(
            f"repair: repair(s) {', '.join(map(str, uncertain))} of {len(repairs)} (counted "
            "from 1) are not certain: what they leave may still entail the query by "
            "reasoning by cases over data values, which rustdl does not do.",
            DataCaseSplitWarning,
            stacklevel=2,
        )
    return repairs


def _prepared_justify_result(self: "PreparedOntology", query):
    """`PreparedOntology.justify` as a `Justifications` result (#625). Emits the same
    warnings."""
    name = "PreparedOntology.justify_result"
    r = _justifications(self._justify_reporting(query))
    _warn_if_explanation_incomplete(name, r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted(name, r.relies_on_trusted_consistency)
    _warn_if_not_minimal(name, r, every=False, stacklevel=3)
    _warn_if_dropped(name, self.dropped)
    _warn_if_universal_role(name, self.universal_role_ordinary)
    _warn_if_data_case_split(name, self.data_case_split_risk)
    return r


def _prepared_justify(self: "PreparedOntology", query):
    """One justification (Manchester axioms) for `query` (see `rustdl.justify`).
    Emits `IncompleteQueryWarning` when a reasoner check gave up, and
    `MinimalityNotGuaranteedWarning` (#625)."""
    name = "PreparedOntology.justify"
    r = _justifications(self._justify_reporting(query))
    _warn_if_explanation_incomplete(name, r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted(name, r.relies_on_trusted_consistency)
    _warn_if_not_minimal(name, r, every=False, stacklevel=3)
    _warn_if_dropped(name, self.dropped)
    _warn_if_universal_role(name, self.universal_role_ordinary)
    _warn_if_data_case_split(name, self.data_case_split_risk)
    return _first(r)


def _prepared_justify_all_result(self: "PreparedOntology", query, max=10):
    """`PreparedOntology.justify_all` as a `Justifications` result (#625). Emits the
    same warnings."""
    name = "PreparedOntology.justify_all_result"
    r = _justifications(self._justify_all_reporting(query, max))
    _warn_if_explanation_incomplete(name, r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted(name, r.relies_on_trusted_consistency)
    _warn_if_not_minimal(name, r, every=True, stacklevel=3)
    _warn_if_dropped(name, self.dropped)
    _warn_if_universal_role(name, self.universal_role_ordinary)
    _warn_if_data_case_split(name, self.data_case_split_risk)
    return r


def _prepared_justify_all(self: "PreparedOntology", query, max=10):
    """Up to `max` justifications for `query` (see `rustdl.justify_all`). Emits
    `IncompleteQueryWarning` when a reasoner check gave up, and
    `MinimalityNotGuaranteedWarning` (#625)."""
    name = "PreparedOntology.justify_all"
    r = _justifications(self._justify_all_reporting(query, max))
    _warn_if_explanation_incomplete(name, r.incomplete, r.depth_capped)
    _warn_if_oracle_trusted(name, r.relies_on_trusted_consistency)
    _warn_if_not_minimal(name, r, every=True, stacklevel=3)
    _warn_if_dropped(name, self.dropped)
    _warn_if_universal_role(name, self.universal_role_ordinary)
    _warn_if_data_case_split(name, self.data_case_split_risk)
    return [list(j) for j in r.justifications]


PreparedOntology.justify = _prepared_justify  # type: ignore[attr-defined]
PreparedOntology.justify_all = _prepared_justify_all  # type: ignore[attr-defined]
PreparedOntology.justify_result = _prepared_justify_result  # type: ignore[attr-defined]
PreparedOntology.justify_all_result = _prepared_justify_all_result  # type: ignore[attr-defined]


def is_consistent(path):
    """True iff the ontology at `path` is consistent. A give-up (budget or node
    cap, no clash witnessed) returns `True` and emits `IncompleteQueryWarning`.
    A `True` that rests on the consistency wedge's model alone (the wedge is not
    proven complete) emits `TrustedConsistencyWarning` (#392). When that wedge
    refuses clauses or its clausifier skipped encodings of axioms (deferrals), the
    warning says how many: its
    model is then a model of a weaker KB (#558)."""
    consistent, incomplete, trusted, refused, deferred, cd_unverified, str_cut = (
        _is_consistent_native(path)
    )
    _warn_if_query_incomplete("is_consistent", incomplete)
    _warn_if_string_check_incomplete("is_consistent", str_cut)
    _warn_if_complex_disjoint_unverified("is_consistent", cd_unverified)
    if trusted:
        gaps = ""
        if refused or deferred:
            gaps = (
                f" The wedge's KB is weaker than the input: {refused} clause(s) it "
                f"cannot match and {deferred} deferral(s) by its clausifier (#558)."
            )
        _warnings.warn(
            "is_consistent: consistent on the consistency wedge's model alone, or on a "
            "main-tableau model where data values may need reasoning by cases; neither "
            "is proven "
            f"(see TrustedConsistencyWarning).{gaps}",
            TrustedConsistencyWarning,
            stacklevel=2,
        )
    return consistent


class TrustedConsistencyWarning(UserWarning):
    """An answer rests on the KB being consistent, and the only evidence for that
    is the wedge finding a model it does not prove complete. Nothing was cut, so
    this is NOT an `IncompleteQueryWarning`.

    - `is_consistent` (#392): the `True` IS that verdict.
      `RUSTDL_WEDGE_CONSISTENCY=0` decides on the main tableau instead, with no
      deadline: on a hard ontology it may not finish (#497; wine does not, #490).
      Where `data_case_split_risk` holds and the ontology has individuals, a
      main-tableau model is trusted too: it does not split data values by cases (#918).
    - `is_class_satisfiable`, `is_subclass_of`, `class_expression_satisfiable` and
      `class_expression_entailed_subclass` (#401): the answer was computed without
      the ABox, which is exact when the KB is consistent and has no nominals. If
      that consistency were ever wrong the answer could only be a miss
      ("satisfiable" / "not subsumed"), never a false positive.
      `RUSTDL_QUERY_TBOX_ONLY=0` seeds the ABox instead. With SWRL rules that can
      matter to the query, the answer is a wedge model of the ontology, ABox
      included, that satisfies the rules; `RUSTDL_RULES_LAST=0` reasons with the
      rules from the start instead.
    - `classify`, `classify_bytes`, `realize`, `diagnose` and the
      `materialize_*` functions over them (#429): the classification took the
      ontology as consistent on the consistency wedge's model alone. If that model
      is wrong the ontology is inconsistent, every class is unsatisfiable, and
      realize should have raised.
    - `justify`, `justify_all`, `repair` (#429): an oracle call answered "not
      entailed" on a trusted wedge model. On a "not entailed" result the verdict
      rests on it; on a justification only its minimality can (every returned
      justification still entails).
    - `object_property_hierarchy`, `data_property_hierarchy` (#732), and (#739)
      `disjoint_object_properties`, `disjoint_data_properties` and the
      `materialize_inferred_*` property functions: the ontology was taken as
      consistent on the consistency wedge's model alone, or on a main-tableau model
      that rested on a pair block under unencoded role chains (#712), as
      `is_consistent` reports it. If that is wrong every property pair is
      entailed."""


def _warn_if_trusted_consistency(name: str, relies: bool) -> None:
    if relies:
        _warnings.warn(
            f"{name} was answered without the ABox, or on a model that satisfies the SWRL "
            "rules; that relies on the KB being consistent, which the wedge found but did "
            "not prove (see TrustedConsistencyWarning).",
            TrustedConsistencyWarning,
            stacklevel=3,
        )


def _warn_if_trusted_wedge_consistency(name: str, trusted: bool, stacklevel: int = 3) -> None:
    # #429: the #392 fact reached through a classification (or justify's oracle).
    if trusted:
        _warnings.warn(
            f"{name} took the ontology as consistent on the consistency wedge's "
            "model alone, or on a main-tableau model where data values may need "
            "reasoning by cases; neither is proven. If that model is wrong the "
            "ontology is inconsistent (see TrustedConsistencyWarning).",
            TrustedConsistencyWarning,
            stacklevel=stacklevel,
        )


def _warn_if_oracle_trusted(name: str, trusted: bool) -> None:
    # #429: a justify / repair oracle call said "not entailed" on a trusted wedge model.
    if trusted:
        _warnings.warn(
            f"{name}: a reasoner check answered 'not entailed' on the consistency "
            "wedge's model alone, which is not proven complete. An empty result may "
            "then be wrong; a non-empty one still holds but may not be minimal, and a "
            "repair may break the query only if that model is right "
            "(see TrustedConsistencyWarning).",
            TrustedConsistencyWarning,
            stacklevel=3,
        )


def _warn_if_classification_universal(result: "Classification") -> "Classification":
    # #543: the flag rides on the result, so no second conversion.
    _warn_if_universal_role("classify", result.universal_role_ordinary, stacklevel=4)
    return result


def _warn_if_classification_data_split(result: "Classification") -> "Classification":
    # #589: the flag rides on the result (masked by a proved inconsistency), so no
    # second conversion.
    _warn_if_data_case_split("classify", result.data_case_split_risk, stacklevel=4)
    return result


def _warn_if_classification_nonsimple(result: "Classification") -> "Classification":
    # #692: the count rides on the result, so no second conversion.
    _warn_if_nonsimple_out_of_profile(
        "classify", result.nonsimple_out_of_profile, stacklevel=4
    )
    return result


def _warn_if_classification_dropped(result: "Classification") -> "Classification":
    # #597: the drops ride on the result, so no second conversion.
    _warn_if_dropped("classify", result.dropped, stacklevel=4)
    return result


def _warn_if_classification_trusted(result: "Classification") -> "Classification":
    _warn_if_trusted_wedge_consistency(
        "classify", result.relies_on_trusted_consistency, stacklevel=4
    )
    return result


class DroppedAxiomsWarning(UserWarning):
    """Conversion dropped axioms it could not represent (an unsupported construct is
    recorded and skipped, never an error), so the engine reasoned over a strictly
    weaker KB: what the answer entails holds, but an entailment may be missing (a
    "satisfiable", a "not entailed", a "consistent" or a missing member, type, value
    or justification may be wrong in that direction). Not an `IncompleteQueryWarning`:
    nothing was cut.

    Emitted by every query (#597): `classify` / `classify_bytes` (the kinds are in
    `Classification.dropped`), the class-expression queries and their `*_result`
    forms (#552; the drops include the query expression's own, and the result's
    `dropped` carries them), `PreparedOntology.justify` / `justify_all`
    (`PreparedOntology.dropped`), and every other path-taking query (`is_consistent`,
    `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`, `instances_of`,
    `realize`, the `materialize_*` functions, the hierarchy, disjointness,
    same/different-individual and property-value queries, `justify`,
    `justify_all`, `diagnose`, `repair` and `debug`).
    `dropped_axioms(path)` reports the same kinds without a query.

    A proved inconsistency does not silence it, as on the CLI: a repair or a
    justification found over the weaker KB may not be one of the full KB.

    Those path-taking queries take the drops from the query's own parse: the native
    converts the parsed ontology once more (`is_consistent`, `is_class_satisfiable`
    and `is_subclass_of` only when something was dropped, since their query reports
    the count), and never parses the file a second time. `debug` warns once, after
    its own queries.

    Behaviour change: before #597 only the class-expression queries warned, so the
    others now warn where they used to be silent, and under `-W error` (or
    `warnings.simplefilter("error")`) they raise on an ontology with dropped axioms.
    Filter by this category to keep the old behaviour:
    `warnings.filterwarnings("ignore", category=rustdl.DroppedAxiomsWarning)`."""


def _warn_if_dropped(name: str, dropped, stacklevel: int = 3) -> None:
    """`dropped` is a dict (kind → count) or `(kind, count)` pairs."""
    pairs = sorted(dropped.items()) if isinstance(dropped, dict) else list(dropped)
    if pairs:
        kinds = ", ".join(f"{k} ×{n}" for k, n in pairs)
        unit = "item(s)" if any(k.startswith("RDF/XML:") for k, _ in pairs) else "axiom(s)"
        _warnings.warn(
            f"{name}: {sum(n for _, n in pairs)} {unit} not understood and dropped "
            f"({kinds}); the answer is computed over a weaker ontology, so an "
            "entailment may be missing (see DroppedAxiomsWarning).",
            DroppedAxiomsWarning,
            stacklevel=stacklevel,
        )


def _conversion_notes(path):
    """#597: `(dropped pairs, universal_role_ordinary, ..._for_roles,
    data_case_split_risk, nonsimple_out_of_profile)` by a parse and conversion of its own: the fallback for a
    native query that did not record its notes (see `_with_conversion_notes`)."""
    dropped, uro, uro_for_roles, dcs, oop = _conversion_notes_native(path)
    return tuple(sorted(dropped.items())), uro, uro_for_roles, dcs, oop


def _query_notes(path):
    """The notes the native query just recorded from its own parse, or the
    fallback."""
    notes = _take_conversion_notes()
    if notes is None:
        return _conversion_notes(path)
    dropped, uro, uro_for_roles, dcs, oop = notes
    return tuple(sorted(dropped.items())), uro, uro_for_roles, dcs, oop


class ConsistencyUndeterminedWarning(UserWarning):
    """Raised when a POSITIVE answer's KB consistency stayed undetermined (#369):
    the consistency wedge stalled or ran out of budget, so the answer may be the
    vacuous one of an inconsistent KB. Emitted by `is_class_satisfiable`
    ("unsatisfiable"), `is_subclass_of` (entailed), `is_instance_of`,
    `instances_of`, `same_individuals`, `different_individuals`,
    `class_expression_instances`, `class_expression_satisfiable` ("unsatisfiable"),
    `class_expression_entailed_subclass` (entailed), `object_property_values`,
    `data_property_values` (a non-empty answer), and `object_property_hierarchy`,
    `data_property_hierarchy` (#732), `disjoint_object_properties`,
    `disjoint_data_properties` and the `materialize_inferred_*` property functions
    (#739): their consistency decision, bounded by `RUSTDL_PROPERTY_CONSISTENCY_MS`
    (old name `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`), gave up, on any answer,
    empty or not; the answer is kept. On
    an ontology with no individual in an ABox assertion
    (class, object property, same, different) and no nominal, the wedge has no
    seed: an answer the main tableau found is checked by a bounded main-tableau
    consistency check instead (#457, `RUSTDL_QUERY_NO_SEED_TAIL`), and warns when
    that check is cut; a told, saturation or query-wedge answer is not checked and
    never warns (docs/known-limitations/tbox-only-inconsistency-light-route.md).
    A KB found inconsistent raises `RustdlError` instead.
    Nothing was cut, so this is NOT an `IncompleteQueryWarning`.
    `RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1` also runs a bounded main-tableau
    check, at a cost."""


def _warn_if_consistency_undetermined(name: str, undetermined: bool) -> None:
    if undetermined:
        _warnings.warn(
            f"{name}: the KB's consistency could not be determined, so this "
            "positive answer may be the vacuous one of an inconsistent KB "
            "(see ConsistencyUndeterminedWarning).",
            ConsistencyUndeterminedWarning,
            stacklevel=3,
        )


def is_class_satisfiable(path, class_iri):
    """True iff `class_iri` is satisfiable (not ⊑ ⊥). If the probe gave up (node
    cap), returns `True` and emits `IncompleteQueryWarning`. Emits
    `TrustedConsistencyWarning` when the answer relies on a trusted consistency
    verdict, and `ConsistencyUndeterminedWarning` (#428) on an "unsatisfiable"
    whose KB consistency stayed undetermined. A KB found inconsistent raises
    `RustdlError`.

    `owl:Thing` / `owl:Nothing` are the built-in ⊤ / ⊥ (#427), declared or not:
    `owl:Nothing` is unsatisfiable, and `owl:Thing` is satisfiable iff the ontology
    is consistent (this IS the consistency check). For `owl:Thing`, a
    `TrustedConsistencyWarning` means what it means on `is_consistent`: the
    verdict rests on the consistency wedge's model alone (#392); no `ABox` was
    dropped, whatever the warning's text says. A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    sat, incomplete, trusted, undetermined, no_verdict, str_cut = (
        _is_class_satisfiable_native(path, class_iri)
    )
    _warn_if_answer_no_verdict("is_class_satisfiable", incomplete, no_verdict)
    _warn_if_string_check_incomplete("is_class_satisfiable", str_cut)
    _warn_if_trusted_consistency("is_class_satisfiable", trusted)
    _warn_if_consistency_undetermined("is_class_satisfiable", undetermined)
    return sat


def is_subclass_of(path, sub, sup):
    """True iff `sub ⊑ sup` is entailed. If the probe gave up (node cap), returns
    `False` and emits `IncompleteQueryWarning`. Emits
    `ConsistencyUndeterminedWarning` (#428) on an entailed answer whose KB
    consistency stayed undetermined. A KB found inconsistent raises `RustdlError`.

    `owl:Thing` / `owl:Nothing` are the built-in ⊤ / ⊥ (#427): `C ⊑ owl:Thing` and
    `owl:Nothing ⊑ C` are always `True`, `C ⊑ owl:Nothing` is `C`'s
    unsatisfiability. An unknown IRI still raises, whatever the other argument. A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    subsumed, incomplete, trusted, undetermined, no_verdict, str_cut = (
        _is_subclass_of_native(path, sub, sup)
    )
    _warn_if_answer_no_verdict("is_subclass_of", incomplete, no_verdict)
    _warn_if_string_check_incomplete("is_subclass_of", str_cut)
    _warn_if_trusted_consistency("is_subclass_of", trusted)
    _warn_if_consistency_undetermined("is_subclass_of", undetermined)
    return subsumed


def is_instance_of(path, class_iri, individual_iri):
    """True iff `individual_iri` is an instance of `class_iri`. If the probe was
    cut (deadline, node cap, depth limit), returns `False` and emits
    `IncompleteQueryWarning`. A probe cut by the decision-depth limit, or by a budget after
    it had hit that limit (#510 C), is first retried once on the deep path under `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` (default 60 s; `0`
    turns the retry off), and the retry's answer is returned (#510). Emits
    `ConsistencyUndeterminedWarning` (#369). A probe that ended in NoVerdict on an
    internal limit (likely a reasoner bug, #449) raises `RustdlError` instead: a "no" is then not known (#493).

    `owl:Thing` / `owl:Nothing` are the built-in ⊤ / ⊥ (#427). Like every class,
    they raise on an inconsistent ontology: `a : owl:Thing` holds anyway, but the
    error is how callers learn the ontology is broken, so ⊤ is no exception. A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    (
        is_inst,
        incomplete,
        undetermined,
        no_verdict,
        depth_capped,
        depth_cap_hit,
        retry_cut,
        str_cut,
    ) = _is_instance_of_native(path, class_iri, individual_iri)
    _warn_if_string_check_incomplete("is_instance_of", str_cut)
    if retry_cut and incomplete and not no_verdict:
        # #510 (2b): the probe hit the depth limit and its deep retry was cut by its own
        # budget or the node cap; name the knobs that can recover it.
        _warnings.warn(
            "is_instance_of: the probe hit the tableau's decision-depth limit, and its "
            "deeper retry was cut by its budget or the node cap, so the False is not a "
            "refutation. Raise RUSTDL_INSTANCE_DEPTH_FALLBACK_MS (default 60000 ms; 0 "
            "turns the retry off) or RUSTDL_QUERY_MAX_NODES (RUSTDL_MAX_NODES, if set, "
            "wins); RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0 runs the deep probe with no time limit.",
            IncompleteQueryWarning,
            stacklevel=2,
        )
    else:
        _warn_if_answer_no_verdict(
            "is_instance_of", incomplete, no_verdict, depth_capped, depth_cap_hit
        )
    _warn_if_consistency_undetermined("is_instance_of", undetermined)
    return is_inst


def instances_of(path, class_iri):
    """Named individuals entailed to be instances of `class_iri`. Emits
    `IncompleteQueryWarning` when a probe was cut (members may be missing), and
    `ConsistencyUndeterminedWarning` (#369). A probe that ended in NoVerdict on an
    internal limit (likely a reasoner bug, #449) is reported by the same warning,
    with that text; the members are still returned (#493; it used to raise)."""
    members, incomplete, undetermined, no_verdict, depth_capped, str_cut = (
        _instances_of_native(path, class_iri)
    )
    _warn_if_string_check_incomplete("instances_of", str_cut)
    _warn_if_list_incomplete("instances_of", incomplete, no_verdict, depth_capped)
    _warn_if_consistency_undetermined("instances_of", undetermined)
    return members


class DirectTypesUnverifiedWarning(UserWarning):
    """Raised by `realize` when some individual has two most-specific types
    whose subsumption could not be decided (#388): a listed type may be a
    superclass of another listed type. Every listed type is still a genuine
    type. Deliberately NOT an `IncompleteQueryWarning`, which means a type may
    be MISSING; this means one may be EXTRA. It is set when the check was cut by
    the per-pair budget or node cap, so more time
    (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS`) can clear it; when the check is off
    (`RUSTDL_REALIZE_VERIFY_DIRECT=0`); and by `realize_saturation_only`, which
    runs no check."""


class WitnessPruneWarning(UserWarning):
    """Raised by `realize`, `materialize_inferred_class_assertions` and
    `materialize_existential_successors` when the pseudo-model prune answered
    "not a type" from a witness model with a known reason to lack an entailed
    type (#387): the witness search chose a disjunct or a merge, or the engine
    that built it set axioms aside. An entailed type may then be MISSING,
    although no probe was cut (so this is not an `IncompleteQueryWarning`).
    Its absence is not a guarantee: it means no known reason for loss, not a
    proof that none was dropped. `RUSTDL_PSEUDO_MODEL=0` probes every pair
    instead, which can be much slower."""


def _warn_if_witness_prune_may_drop(name: str, may_drop: bool) -> None:
    if may_drop:
        _warnings.warn(
            f"{name}: the pseudo-model prune answered 'not a type' from a "
            "witness model built by a choice (or with axioms set aside), so an "
            "entailed type may be missing; RUSTDL_PSEUDO_MODEL=0 probes every "
            "pair instead (slower).",
            WitnessPruneWarning,
            stacklevel=3,
        )


def realize(path):
    """Map each named individual to its most-specific entailed types. Emits
    `IncompleteQueryWarning` when an instance probe was cut (types may be
    missing), and `DirectTypesUnverifiedWarning` when two most-specific types
    of an individual could not be compared (a listed type may not be the most
    specific), and `WitnessPruneWarning` when the pseudo-model prune may have
    dropped an entailed type (#387). Emits `TrustedConsistencyWarning` when the
    classification underneath took the ontology as consistent on the
    consistency wedge's model alone (#429). A probe that ended in NoVerdict on an
    internal limit (likely a reasoner bug, #449) is reported by
    `IncompleteQueryWarning` with that text; the types are still returned (#493;
    it used to raise)."""
    (
        types,
        incomplete,
        unverified,
        may_drop,
        trusted,
        no_verdict,
        depth_capped,
        cd_unverified,
        str_cut,
    ) = _realize_native(path)
    _warn_if_list_incomplete("realize", incomplete, no_verdict, depth_capped)
    _warn_if_string_check_incomplete("realize", str_cut)
    _warn_if_complex_disjoint_unverified("realize", cd_unverified)
    _warn_if_trusted_wedge_consistency("realize", trusted)
    _warn_if_direct_types_unverified("realize", unverified)
    _warn_if_witness_prune_may_drop("realize", may_drop)
    return types


def _warn_if_string_check_incomplete(name: str, cut: int) -> None:
    # #722 stage 3b: the string-language check budget cut some products.
    if cut:
        _warnings.warn(
            f"{name}: {cut} string-language check(s) were cut at the "
            "RUSTDL_STRING_CHECK_WORK budget (#722), so a datatype clash may be "
            "missing (never a false one). A larger RUSTDL_STRING_CHECK_WORK may "
            "decide it.",
            IncompleteQueryWarning,
            stacklevel=3,
        )


def _warn_if_complex_disjoint_unverified(name: str, unverified: int) -> None:
    # #613: the answer rests on the clause set without the complex
    # DisjointClasses / DisjointUnion encodings, because the run with them was cut.
    if unverified:
        _warnings.warn(
            f"{name}: {unverified} verdict(s) rest on a run without the complex "
            "DisjointClasses / DisjointUnion encodings, because the run with them was "
            "cut (#613), so an entailment they cause may be missing (never a false "
            "one). A larger RUSTDL_COMPLEX_DISJOINT_VERIFY_MS may decide it.",
            IncompleteQueryWarning,
            stacklevel=3,
        )


def _warn_if_direct_types_unverified(name: str, unverified: bool) -> None:
    if unverified:
        _warnings.warn(
            f"{name}: some individual has two most-specific types whose "
            "subsumption could not be decided, so a listed type may be a "
            "superclass of another; every listed type is a genuine type.",
            DirectTypesUnverifiedWarning,
            stacklevel=3,
        )


def materialize_inferred_subclass_axioms(path):
    """Every entailed `(sub, sup)` pair of named classes, read off `classify`
    (reflexive pairs, `owl:Thing`/`owl:Nothing` and unsatisfiable subclasses
    left out). Emits the same `IncompleteClassificationWarning`s as `classify`
    when the classification may be missing subsumptions (#391). It runs an
    unbounded `classify` and takes no budget arguments, so a warning that
    suggests passing `per_pair_timeout_ms` / `global_timeout_ms` or checking
    `result` refers to `rustdl.classify`, which exposes both."""
    pairs, classification = _materialize_inferred_subclass_axioms_native(path)
    _warn_if_incomplete(classification)
    _warn_if_trusted_wedge_consistency(
        "materialize_inferred_subclass_axioms",
        classification.relies_on_trusted_consistency,
    )
    return pairs


def materialize_inferred_class_assertions(path):
    """A `(class, individual)` pair for each MOST-SPECIFIC entailed type of each
    named individual, as `realize` reports them (not every entailed type).
    Emits `IncompleteQueryWarning` when an instance probe was cut (types may be
    missing) and `DirectTypesUnverifiedWarning` when a listed type may be a
    superclass of another (#388, #391), and `WitnessPruneWarning` when the
    pseudo-model prune may have dropped a type (#387)."""
    (
        pairs,
        incomplete,
        unverified,
        may_drop,
        trusted,
        no_verdict,
        depth_capped,
        cd_unverified,
    ) = _materialize_inferred_class_assertions_native(path)
    _warn_if_list_incomplete(
        "materialize_inferred_class_assertions", incomplete, no_verdict, depth_capped
    )
    _warn_if_complex_disjoint_unverified(
        "materialize_inferred_class_assertions", cd_unverified
    )
    _warn_if_trusted_wedge_consistency("materialize_inferred_class_assertions", trusted)
    _warn_if_direct_types_unverified("materialize_inferred_class_assertions", unverified)
    _warn_if_witness_prune_may_drop("materialize_inferred_class_assertions", may_drop)
    return pairs


def materialize_existential_successors(path):
    """Entailed existential successors as `(subject, property, witness_blank,
    filler_class)`: a blank-node representation of entailed `a : ∃R.C`, not
    ground triples. Emits `IncompleteQueryWarning` when an instance probe of the
    `realize` run underneath was cut, so rows may be missing (#391), and
    `WitnessPruneWarning` when its pseudo-model prune may have dropped a type
    (#387)."""
    rows, incomplete, may_drop, trusted, no_verdict, depth_capped = (
        _materialize_existential_successors_native(path)
    )
    _warn_if_list_incomplete(
        "materialize_existential_successors", incomplete, no_verdict, depth_capped
    )
    _warn_if_trusted_wedge_consistency("materialize_existential_successors", trusted)
    _warn_if_witness_prune_may_drop("materialize_existential_successors", may_drop)
    return rows


class StructuralGapWarning(UserWarning):
    """Raised by the STRUCTURAL property queries (`object_property_hierarchy`,
    `data_property_hierarchy`, `disjoint_object_properties`,
    `disjoint_data_properties`, `data_property_values` and the matching
    `materialize_inferred_*` functions) when the ontology contains constructs
    those closures do not reason with and that can entail a relation they would
    report (issues #389, #390). The message names them. Nothing was cut by a
    budget, so this is deliberately NOT an `IncompleteQueryWarning`: re-running
    with more time changes nothing. No warning does not prove completeness."""


def _warn_if_structural_gaps(name: str, gaps: "list[str]") -> None:
    if gaps:
        _warnings.warn(
            f"{name} is structural and this ontology has constructs it does not "
            f"reason with, so entailed entries may be missing: {', '.join(gaps)}.",
            StructuralGapWarning,
            stacklevel=3,
        )


def _structural(name, native):
    def wrapper(path):
        result, gaps, undetermined = native(path)
        _warn_if_structural_gaps(name, gaps)
        _warn_if_consistency_undetermined(name, undetermined)
        return result

    wrapper.__name__ = name
    wrapper.__qualname__ = name
    wrapper.__doc__ = (native.__doc__ or "") + (
        "\n\nEmits `StructuralGapWarning` when the ontology has constructs this "
        "structural closure ignores (see `StructuralGapWarning`), and "
        "`ConsistencyUndeterminedWarning` (#369)."
    )
    return wrapper


def _structural_decided(name, native):
    """#739: `_structural` for a property surface that decides the KB's consistency
    (the same bounded decision as `object_property_hierarchy`)."""

    def wrapper(path):
        result, gaps, undetermined, trusted, str_cut = native(path)
        _warn_if_structural_gaps(name, gaps)
        _warn_if_string_check_incomplete(name, str_cut)
        _warn_if_consistency_undetermined(name, undetermined)
        _warn_if_trusted_wedge_consistency(name, trusted)
        return result

    wrapper.__name__ = name
    wrapper.__qualname__ = name
    wrapper.__doc__ = (native.__doc__ or "") + (
        "\n\nEmits `StructuralGapWarning` when the ontology has constructs this "
        "structural closure ignores (see `StructuralGapWarning`). Raises `RustdlError` "
        "if the ontology is inconsistent; emits `ConsistencyUndeterminedWarning` when "
        "its consistency could not be decided within the budget, and "
        "`TrustedConsistencyWarning` when it rests on an unproven model (#739), and "
        "`IncompleteQueryWarning` when the decision's string-language check was cut "
        "(#722)."
    )
    return wrapper


def materialize_inferred_property_assertions(path):
    """Every inferred object property assertion `(subject, property, object)`
    entailed over named individuals (asserted + derived via property hierarchy /
    inverse / symmetric / role chains / transitivity). Sound under-approximation
    (no anonymous-witness, disjunctive-derived or rule-derived edges). Raises if the
    ontology is inconsistent. Emits `StructuralGapWarning` when SWRL rules were applied,
    whose edges are not listed (`object_property_values` looks for them), `ConsistencyUndeterminedWarning` when its consistency
    could not be decided within the budget, and `TrustedConsistencyWarning` when it
    rests on an unproven model (#739)."""
    rows, gaps, undetermined, trusted, str_cut = (
        _materialize_inferred_property_assertions_native(path)
    )
    _warn_if_structural_gaps("materialize_inferred_property_assertions", gaps)
    _warn_if_string_check_incomplete("materialize_inferred_property_assertions", str_cut)
    _warn_if_consistency_undetermined(
        "materialize_inferred_property_assertions", undetermined
    )
    _warn_if_trusted_wedge_consistency("materialize_inferred_property_assertions", trusted)
    return rows


disjoint_object_properties = _structural_decided(
    "disjoint_object_properties", _disjoint_object_properties_native
)
disjoint_data_properties = _structural_decided(
    "disjoint_data_properties", _disjoint_data_properties_native
)
data_property_values = _structural("data_property_values", _data_property_values_native)
materialize_inferred_data_property_assertions = _structural_decided(
    "materialize_inferred_data_property_assertions",
    _materialize_inferred_data_property_assertions_native,
)
materialize_inferred_subobjectproperty_axioms = _structural_decided(
    "materialize_inferred_subobjectproperty_axioms",
    _materialize_inferred_subobjectproperty_axioms_native,
)
materialize_inferred_subdataproperty_axioms = _structural_decided(
    "materialize_inferred_subdataproperty_axioms",
    _materialize_inferred_subdataproperty_axioms_native,
)


def object_property_hierarchy(path):
    """Inferred object property hierarchy: `(equivalent_groups,
    direct_subsumptions)`. Structural; emits `StructuralGapWarning` when the
    ontology has constructs it ignores. Raises if the ontology is inconsistent, and
    emits `ConsistencyUndeterminedWarning` when its consistency could not be decided
    within the budget, or `TrustedConsistencyWarning` when it rests on the consistency
    wedge's unverified model (#732)."""
    groups, direct, gaps, undetermined, trusted, str_cut = (
        _object_property_hierarchy_native(path)
    )
    _warn_if_structural_gaps("object_property_hierarchy", gaps)
    _warn_if_string_check_incomplete("object_property_hierarchy", str_cut)
    _warn_if_consistency_undetermined("object_property_hierarchy", undetermined)
    _warn_if_trusted_wedge_consistency("object_property_hierarchy", trusted)
    return groups, direct


def data_property_hierarchy(path):
    """Inferred data property hierarchy: `(equivalent_groups,
    direct_subsumptions)`. Structural; emits `StructuralGapWarning` when the
    ontology has constructs it ignores. Raises if the ontology is inconsistent, and
    emits `ConsistencyUndeterminedWarning` when its consistency could not be decided
    within the budget, or `TrustedConsistencyWarning` when it rests on the consistency
    wedge's unverified model (#732)."""
    groups, direct, gaps, undetermined, trusted, str_cut = (
        _data_property_hierarchy_native(path)
    )
    _warn_if_structural_gaps("data_property_hierarchy", gaps)
    _warn_if_string_check_incomplete("data_property_hierarchy", str_cut)
    _warn_if_consistency_undetermined("data_property_hierarchy", undetermined)
    _warn_if_trusted_wedge_consistency("data_property_hierarchy", trusted)
    return groups, direct

def disjoint_classes(path):
    """Entailed disjoint named-class pairs `(c, d)` — `C ⊓ D` is proven
    unsatisfiable. Bounded by a 1s per-pair deadline; emits
    `IncompleteQueryWarning` when the budget was exhausted, or when classify's
    completeness guarantee does not hold (outside pure EL, or conversion dropped an
    axiom, an unresolved `Import` included since #579; see
    `IncompleteQueryWarning`)."""
    pairs, incomplete = _disjoint_classes_native(path)
    _warn_if_query_incomplete("disjoint_classes", incomplete)
    return pairs


def same_individuals(path):
    """Entailed same-individual equivalence groups (asserted +
    functional-forced + entailed). Bounded by a 1s per-pair deadline; emits
    `IncompleteQueryWarning` when the budget was exhausted (see
    `IncompleteQueryWarning`) — note this fires whenever ANY extension probe
    beyond the seed ran, even if no new group was found, and (#579) whenever
    conversion dropped an axiom: the seed is complete only for the converted
    axioms."""
    groups, incomplete, undetermined = _same_individuals_native(path)
    _warn_if_query_incomplete("same_individuals", incomplete)
    _warn_if_consistency_undetermined("same_individuals", undetermined)
    return groups


def different_individuals(path):
    """Entailed different-individual pairs `(a, b)` — `{a} ⊓ {b}` is proven
    unsatisfiable. Bounded by a 1s per-pair deadline; emits
    `IncompleteQueryWarning` when the budget was exhausted (see
    `IncompleteQueryWarning`)."""
    pairs, incomplete, undetermined = _different_individuals_native(path)
    _warn_if_query_incomplete("different_individuals", incomplete)
    _warn_if_consistency_undetermined("different_individuals", undetermined)
    return pairs


def object_property_values(path):
    """Inferred object property values `(subject, property, object)` over
    named individuals, with those that SWRL rules derive (each one proved; at most
    10,000 are tried, for at most a minute). Bounded by a 1s per-pair deadline; emits
    `IncompleteQueryWarning` when the budget was exhausted, an axiom lies outside
    the edge-complete whitelist, the bounded extension ran, or (#579) conversion
    dropped an axiom (see `IncompleteQueryWarning`), and
    `ConsistencyUndeterminedWarning` (#369)."""
    triples, incomplete, undetermined = _object_property_values_native(path)
    _warn_if_query_incomplete("object_property_values", incomplete)
    _warn_if_consistency_undetermined("object_property_values", undetermined)
    return triples


def _ce_note(name: str, native: dict) -> dict:
    # #543: the flag of the PROBED conversion, so a universal role used only in the
    # query expression is caught too.
    _warn_if_universal_role(name, native["universal_role_ordinary"], stacklevel=4)
    # #589: likewise the probed conversion's, so a data range in the query counts.
    _warn_if_data_case_split(name, native["data_case_split_risk"], stacklevel=4)
    return native


def _ce_verdict(native: dict) -> ClassExpressionVerdict:
    return ClassExpressionVerdict(
        holds=native["holds"],
        incomplete=native["incomplete"],
        completeness_guaranteed=native["completeness_guaranteed"],
        relies_on_trusted_consistency=native["relies_on_trusted_consistency"],
        consistency_undetermined=native["consistency_undetermined"],
        no_verdict=native["no_verdict"],
        dropped=tuple(sorted(native["dropped"].items())),
        universal_role_ordinary=native["universal_role_ordinary"],
        data_case_split_risk=native["data_case_split_risk"],
    )


def _ce_instances(native: dict) -> ClassExpressionInstances:
    return ClassExpressionInstances(
        individuals=tuple(native["individuals"]),
        incomplete=native["incomplete"],
        completeness_guaranteed=native["completeness_guaranteed"],
        consistency_undetermined=native["consistency_undetermined"],
        no_verdict=native["no_verdict"],
        depth_capped=native["depth_capped"],
        dropped=tuple(sorted(native["dropped"].items())),
        universal_role_ordinary=native["universal_role_ordinary"],
        data_case_split_risk=native["data_case_split_risk"],
    )


def class_expression_satisfiable_result(path, ce):
    """`class_expression_satisfiable` as a `ClassExpressionVerdict` (#552): `holds`
    plus `completeness_guaranteed` (the answer came off the pure-EL fast path, nothing
    gave up, nothing was dropped, and the KB's consistency is decided and not
    trusted), `dropped` (the kinds the conversion dropped, the query expression's
    included) and the other signals. Emits the same warnings as
    `class_expression_satisfiable`."""
    r = _ce_verdict(_ce_note("class_expression_satisfiable", _class_expression_satisfiable_native(path, ce)))
    _warn_if_answer_no_verdict("class_expression_satisfiable", r.incomplete, r.no_verdict)
    _warn_if_trusted_consistency("class_expression_satisfiable", r.relies_on_trusted_consistency)
    _warn_if_consistency_undetermined(
        "class_expression_satisfiable", r.consistency_undetermined
    )
    _warn_if_dropped("class_expression_satisfiable", r.dropped)
    return r


def class_expression_satisfiable(path, ce):
    """True iff the Manchester-syntax class expression `ce` is satisfiable
    w.r.t. the ontology at `path` (`ce` is resolved against the ontology's
    own prefix map, e.g. `:A`). If the probe gave up (node cap), returns `True`
    and emits `IncompleteQueryWarning`, as `is_class_satisfiable` does; an
    answer off the pure-EL fragment no longer warns. Emits
    `ConsistencyUndeterminedWarning` (#369), and `DroppedAxiomsWarning` when
    conversion dropped axioms (#552). A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493).
    `class_expression_satisfiable_result` returns the signals with the answer."""
    r = _ce_verdict(_ce_note("class_expression_satisfiable", _class_expression_satisfiable_native(path, ce)))
    _warn_if_answer_no_verdict("class_expression_satisfiable", r.incomplete, r.no_verdict)
    _warn_if_trusted_consistency("class_expression_satisfiable", r.relies_on_trusted_consistency)
    _warn_if_consistency_undetermined(
        "class_expression_satisfiable", r.consistency_undetermined
    )
    _warn_if_dropped("class_expression_satisfiable", r.dropped)
    return r.holds


def class_expression_entailed_subclass_result(path, sub_ce, sup_ce):
    """`class_expression_entailed_subclass` as a `ClassExpressionVerdict` (#552); see
    `class_expression_satisfiable_result`. Emits the same warnings as
    `class_expression_entailed_subclass`."""
    r = _ce_verdict(_ce_note("class_expression_entailed_subclass", _class_expression_entailed_subclass_native(path, sub_ce, sup_ce)))
    name = "class_expression_entailed_subclass"
    _warn_if_answer_no_verdict(name, r.incomplete, r.no_verdict)
    _warn_if_trusted_consistency(name, r.relies_on_trusted_consistency)
    _warn_if_consistency_undetermined(name, r.consistency_undetermined)
    _warn_if_dropped(name, r.dropped)
    return r


def class_expression_entailed_subclass(path, sub_ce, sup_ce):
    """True iff `sub_ce ⊑ sup_ce` is entailed w.r.t. the ontology at `path`
    (both Manchester-syntax class expressions, resolved against the
    ontology's own prefix map). If the probe gave up (node cap), returns `False`
    and emits `IncompleteQueryWarning`, as `is_subclass_of` does; an answer off
    the pure-EL fragment no longer warns. Emits
    `ConsistencyUndeterminedWarning` (#369), and `DroppedAxiomsWarning` when
    conversion dropped axioms (#552). A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493).
    `class_expression_entailed_subclass_result` returns the signals with the answer."""
    r = _ce_verdict(_ce_note("class_expression_entailed_subclass", _class_expression_entailed_subclass_native(path, sub_ce, sup_ce)))
    name = "class_expression_entailed_subclass"
    _warn_if_answer_no_verdict(name, r.incomplete, r.no_verdict)
    _warn_if_trusted_consistency(name, r.relies_on_trusted_consistency)
    _warn_if_consistency_undetermined(name, r.consistency_undetermined)
    _warn_if_dropped(name, r.dropped)
    return r.holds


def class_expression_instances_result(path, ce):
    """`class_expression_instances` as a `ClassExpressionInstances` (#552):
    `individuals` plus `completeness_guaranteed` (the list came off the realize
    saturation fast path, no probe was cut, nothing was dropped, and the KB's
    consistency was checked and decided), `dropped` and the other signals. Emits the
    same warnings as `class_expression_instances`."""
    r = _ce_instances(_ce_note("class_expression_instances", _class_expression_instances_native(path, ce)))
    name = "class_expression_instances"
    _warn_if_list_incomplete(name, r.incomplete, r.no_verdict, r.depth_capped)
    _warn_if_consistency_undetermined(name, r.consistency_undetermined)
    _warn_if_dropped(name, r.dropped)
    return r


def class_expression_instances(path, ce):
    """Named individuals provably in the Manchester-syntax class expression
    `ce` w.r.t. the ontology at `path` (resolved against the ontology's own
    prefix map). Emits `IncompleteQueryWarning` when an instance probe was cut
    (members may be missing; those returned are sound), as `instances_of`
    does; an answer off the pure-EL fragment no longer warns.
    Emits `ConsistencyUndeterminedWarning` (#369), and `DroppedAxiomsWarning` when
    conversion dropped axioms (#552). A probe that ended in NoVerdict on
    an internal limit (likely a reasoner bug, #449) is reported by
    `IncompleteQueryWarning` with that text; the members are still returned (#493).
    `class_expression_instances_result` returns the signals with the members."""
    r = _ce_instances(_ce_note("class_expression_instances", _class_expression_instances_native(path, ce)))
    name = "class_expression_instances"
    _warn_if_list_incomplete(name, r.incomplete, r.no_verdict, r.depth_capped)
    _warn_if_consistency_undetermined(name, r.consistency_undetermined)
    _warn_if_dropped(name, r.dropped)
    return list(r.individuals)


def _resolve_global_timeout(global_timeout_ms, global_deadline_ms):
    """Reconcile the canonical `global_timeout_ms` with the deprecated
    `global_deadline_ms` alias (kept working for backward compatibility)."""
    if global_deadline_ms is not None:
        _warnings.warn(
            "global_deadline_ms is deprecated; use global_timeout_ms instead.",
            DeprecationWarning,
            stacklevel=3,
        )
        return global_deadline_ms
    return global_timeout_ms


def classify(
    path,
    *,
    per_pair_timeout_ms=100,
    global_timeout_ms=60000,
    saturation_only=False,
    global_deadline_ms=None,
):
    """Classify the ontology at `path` (format auto-detected from the
    extension: .ofn / .owx / .owl / .rdf / .omn).

    Bounded by default so it can't hang on hard (wine-class) ontologies:
    `per_pair_timeout_ms` bounds each subsumption test (default 100), and
    `global_timeout_ms` bounds the TOTAL wall (default 60000 = 60s). Set
    either to `0` to disable that bound; both `0` = unbounded/complete.
    Pairs cut by a timeout are recorded as "not subsumed" — sound, but the
    result may be incomplete; an `IncompleteClassificationWarning` is
    emitted when that happens, and `result.complete` /
    `result.timed_out_pairs` report it. The same warning is emitted when the
    wedge ran without role-hierarchy matching (`result.wedge_hierarchy_blind`),
    which no timeout setting fixes. `saturation_only=True` skips the
    tableau (EL-closure under-approximation; fast).

    `global_deadline_ms` is a deprecated alias for `global_timeout_ms`."""
    global_timeout_ms = _resolve_global_timeout(global_timeout_ms, global_deadline_ms)
    return _warn_if_classification_nonsimple(_warn_if_classification_data_split(_warn_if_classification_universal(_warn_if_classification_dropped(_warn_if_classification_trusted(_warn_if_incomplete(
        _classify_native(
            path,
            per_pair_timeout_ms=per_pair_timeout_ms,
            global_deadline_ms=global_timeout_ms,
            saturation_only=saturation_only,
        )
    ))))))


def classify_bytes(
    data,
    *,
    format,
    per_pair_timeout_ms=100,
    global_timeout_ms=60000,
    saturation_only=False,
    global_deadline_ms=None,
):
    """Like `classify`, but from in-memory `data` with an explicit
    `format` ("ofn" | "owx" | "rdf-xml" | "omn"). See `classify` for the
    timeout/completeness semantics. `global_deadline_ms` is a deprecated
    alias for `global_timeout_ms`."""
    global_timeout_ms = _resolve_global_timeout(global_timeout_ms, global_deadline_ms)
    return _warn_if_classification_nonsimple(_warn_if_classification_data_split(_warn_if_classification_universal(_warn_if_classification_dropped(_warn_if_classification_trusted(_warn_if_incomplete(
        _classify_bytes_native(
            data,
            format=format,
            per_pair_timeout_ms=per_pair_timeout_ms,
            global_deadline_ms=global_timeout_ms,
            saturation_only=saturation_only,
        )
    ))))))


def debug(path):
    """One-call ontology diagnosis → a Diagnosis result object.

    Supports attribute access (d.consistent, d.roots[0].justification,
    d.inconsistency.repairs) AND legacy dict access
    (d["roots"][0]["justification"], dict(d), iteration). For JSON use
    json.dumps(d.to_dict()).

    Consistent ontology → Diagnosis(consistent=True, unsatisfiable=..., roots=[Root...],
    derived=[Derived...], inconsistency=None). Inconsistent → consistent=False, empties,
    inconsistency=Inconsistency(...). Read-only; sound by construction. Emits
    `IncompleteQueryWarning` when a reasoner check under it gave up (#396), through
    `diagnose`, `justify` and `repair`, `CompletenessNotGuaranteedWarning` (#752) through
    `diagnose` when the unsatisfiable-class list is not guaranteed complete, and
    `DroppedAxiomsWarning` / `UniversalRoleWarning` / `DataCaseSplitWarning` once, after
    them (#597, #589)."""
    _take_conversion_notes()
    seen = []

    def _justify_quietly(p, q):
        # #625: the minimality warning is `debug`'s, once; the others stay per call.
        r = _justifications(_justify_native(p, q))
        _warn_if_explanation_incomplete("justify", r.incomplete, r.depth_capped)
        _warn_if_oracle_trusted("justify", r.relies_on_trusted_consistency)
        seen.append(r)
        return r

    result = _debug(
        path,
        getattr(diagnose, "__wrapped__", diagnose),
        _justify_quietly,
        getattr(repair, "__wrapped__", repair),
    )
    dropped, uro, _, dcs, oop = _query_notes(path)
    _warn_if_dropped("debug", dropped, stacklevel=3)
    _warn_if_universal_role("debug", uro, stacklevel=3)
    _warn_if_data_case_split("debug", dcs, stacklevel=3)
    _warn_if_nonsimple_out_of_profile("debug", oop, stacklevel=3)
    unguaranteed = [r for r in seen if r.minimal and not r.minimal[0]]
    causes = sorted({c for r in unguaranteed for c in _minimality_causes(r)})
    if causes:
        _warnings.warn(
            f"debug: minimality is not guaranteed for {len(unguaranteed)} "
            f"justification(s) ({'; '.join(causes)}): each still entails, but a "
            "smaller subset may too; `minimal` on each Root / Inconsistency says which "
            "(see MinimalityNotGuaranteedWarning).",
            MinimalityNotGuaranteedWarning,
            stacklevel=2,
        )
    return result


def _section(cls, j: Justifications, **fields):
    """#625: a `Root` / `Inconsistency` from a `Justifications` (at most one)."""
    return cls(
        justification=j.justifications[0] if j.justifications else (),
        # Nothing found (a give-up) claims no minimality.
        minimal=j.minimal[0] if j.minimal else False,
        **fields,
    )


def _debug(path, diagnose, justify, repair):
    # The callers pass the unwrapped queries, so their conversion notes are not
    # warned once per call (#597): `debug` warns them once.
    consistent, roots, derived = diagnose(path)
    if not consistent:
        return Diagnosis(
            consistent=False,
            unsatisfiable=(),
            roots=(),
            derived=(),
            inconsistency=_section(
                Inconsistency, justify(path, ["inconsistent"]),
                repairs=tuple(tuple(r) for r in repair(path, ["inconsistent"], 10)),
            ),
        )
    root_objs = tuple(
        _section(
            Root, justify(path, ["unsat", r]),
            iri=r,
            repairs=tuple(tuple(x) for x in repair(path, ["unsat", r], 10)),
            derives=tuple(d for (d, rs) in derived if r in rs),
        )
        for r in roots
    )
    return Diagnosis(
        consistent=True,
        unsatisfiable=tuple(list(roots) + [d for (d, _) in derived]),
        roots=root_objs,
        derived=tuple(Derived(iri=d, roots=tuple(rs)) for (d, rs) in derived),
        inconsistency=None,
    )


class UniversalRoleWarning(UserWarning):
    """The ontology uses a universal role (`owl:topObjectProperty`, a property above
    it, or `owl:topDataProperty` outside the super-property position) where its
    universal-role semantics could change an answer (#543). rustdl treats it as an
    ordinary property: positive answers are sound, but a negative answer
    ("satisfiable", "not subsumed", "not an instance", "consistent") or a missing
    entailment may be wrong. `universal_role_ordinary(path)` reports the same fact,
    and `Classification.universal_role_ordinary` carries it for `classify`."""


def _warn_if_universal_role(name: str, flagged: bool, stacklevel: int = 3) -> None:
    if flagged:
        _warnings.warn(
            f"{name}: owl:topObjectProperty or owl:topDataProperty is used here as "
            "the universal role, which rustdl treats as an ordinary property. Positive answers are sound; a "
            "negative answer or a missing entailment may be wrong "
            "(see UniversalRoleWarning).",
            UniversalRoleWarning,
            stacklevel=stacklevel,
        )


class DataCaseSplitWarning(UserWarning):
    """Some data range may need reasoning by cases over its values, which rustdl does
    not do (#589): a range that is not a single value (`DataOneOf` of several
    values, a datatype restriction, a union) meets another range of its datatype
    without a seeded subsumption into it. rustdl reads each data range as an atom, so
    `C ⊑ ∃d.{1,2}`, `hasValue(d,1) ⊑ E` and `hasValue(d,2) ⊑ E`, which entail
    `C ⊑ E`, give no `C ⊑ E`. Positive answers are sound, but a negative answer
    ("satisfiable", "not subsumed", "not an instance", "consistent") or a missing
    entailment may be wrong. Not an `IncompleteQueryWarning`: nothing was cut.
    `rustdl.data_case_split_risk(path)` reports the same fact, and
    `Classification.data_case_split_risk` carries it for `classify` (voiding
    `completeness_guaranteed`). Emitted wherever `UniversalRoleWarning` is, with the
    same masking by a proved inconsistency."""


class NonSimpleOutOfProfileWarning(UserWarning):
    """Some axiom restricts a non-simple property (transitive, the result of a
    property chain, or above one) outside OWL 2 DL (#692): `Functional`,
    `InverseFunctional`, `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` on
    one, or `≤n` (`n ≥ 1`), `≥n` (`n ≥ 2`) or `Self` on one. HermiT refuses such an
    ontology. rustdl reasons with the axioms, but its saturator does not merge on such
    a functional property, so positive answers are sound and a negative answer or a
    missing entailment may be wrong. Not an `IncompleteQueryWarning`: nothing was cut.
    `Classification.nonsimple_out_of_profile` carries the count for `classify`
    (voiding `completeness_guaranteed`). Not masked by a proved inconsistency."""


def _warn_if_nonsimple_out_of_profile(name: str, count: int, stacklevel: int = 3) -> None:
    if count:
        _warnings.warn(
            f"{name}: {count} axiom(s) restrict a non-simple (transitive or "
            "chain-derived) property outside OWL 2 DL. Positive answers are sound; a "
            "negative answer or a missing entailment may be wrong "
            "(see NonSimpleOutOfProfileWarning).",
            NonSimpleOutOfProfileWarning,
            stacklevel=stacklevel,
        )


def _warn_if_data_case_split(name: str, flagged: bool, stacklevel: int = 3) -> None:
    if flagged:
        _warnings.warn(
            f"{name}: a data range here may need reasoning by cases (a range that is "
            "not a single value meets another of its datatype), which rustdl does not "
            "do. Positive answers are sound; a negative answer or a missing entailment "
            "may be wrong (see DataCaseSplitWarning).",
            DataCaseSplitWarning,
            stacklevel=stacklevel,
        )


# #543: the role-level functions, which take the role-level flag (a role above a top
# property, or since #624 a property disjointness with a universal member: role
# consequences these functions do not list), as the CLI's role-level commands do
# (`property-values`, `property-hierarchy`, `disjoint`, `individuals`). #619: the list
# used to stop at the first two.
_ROLE_LEVEL = frozenset({
    "object_property_values",
    "data_property_values",
    "materialize_inferred_property_assertions",
    "materialize_inferred_data_property_assertions",
    "materialize_inferred_subobjectproperty_axioms",
    "materialize_inferred_subdataproperty_axioms",
    "object_property_hierarchy",
    "data_property_hierarchy",
    "disjoint_object_properties",
    "disjoint_data_properties",
    "same_individuals",
    "different_individuals",
})


# #543: a proved inconsistency masks the flag (every entailment holds), as in
# `classify` and the CLI's `consistent`: `is_consistent` warns only on `True`. The same
# masking applies to #589's `data_case_split_risk`.
_MASKED_BY_INCONSISTENCY = {"is_consistent": lambda consistent: consistent}


def _with_conversion_notes(name, fn):
    """Wrap a path-taking query so it warns `DroppedAxiomsWarning` (#597),
    `UniversalRoleWarning` (#543) and `DataCaseSplitWarning` (#589) after answering,
    from the notes its native recorded from its own parse (`_query_notes`). A proved
    inconsistency masks the universal role and the data case split, not the drops.
    The data flag has no role-level form: the role-level functions take the
    class-level one, as the CLI's role-level commands do."""

    @_functools.wraps(fn)
    def wrapper(path, *args, **kwargs):
        _take_conversion_notes()  # discard any left by a query that raised
        result = fn(path, *args, **kwargs)
        dropped, uro, uro_for_roles, dcs, oop = _query_notes(path)
        _warn_if_dropped(name, dropped, stacklevel=3)
        _warn_if_nonsimple_out_of_profile(name, oop, stacklevel=3)
        if _MASKED_BY_INCONSISTENCY.get(name, lambda _r: True)(result):
            _warn_if_universal_role(
                name, uro_for_roles if name in _ROLE_LEVEL else uro, stacklevel=3
            )
            _warn_if_data_case_split(name, dcs, stacklevel=3)
        return result

    return wrapper


# #543/#597/#589: every path-taking surface whose answer can be a definite negative or an
# incomplete list. `classify` / `classify_bytes` read the flags off the result
# instead (no second conversion); `debug` calls the unwrapped queries and warns
# once itself; the class-expression queries read `dropped` off their own result.
for _name in (
    "justify",
    "justify_all",
    "justify_result",
    "justify_all_result",
    "diagnose",
    "repair",
    "is_consistent",
    "is_class_satisfiable",
    "is_subclass_of",
    "is_instance_of",
    "instances_of",
    "realize",
    "materialize_inferred_subclass_axioms",
    "materialize_inferred_class_assertions",
    "materialize_existential_successors",
    "materialize_inferred_property_assertions",
    "materialize_inferred_data_property_assertions",
    "materialize_inferred_subobjectproperty_axioms",
    "materialize_inferred_subdataproperty_axioms",
    "object_property_hierarchy",
    "data_property_hierarchy",
    "disjoint_classes",
    "disjoint_object_properties",
    "disjoint_data_properties",
    "same_individuals",
    "different_individuals",
    "object_property_values",
    "data_property_values",
):
    globals()[_name] = _with_conversion_notes(_name, globals()[_name])
del _name


__all__ = [
    "__version__",
    "examples",
    "Classification",
    "IncompleteClassificationWarning",
    "IncompleteQueryWarning",
    "DirectTypesUnverifiedWarning",
    "WitnessPruneWarning",
    "StructuralGapWarning",
    "TrustedConsistencyWarning",
    "ConsistencyUndeterminedWarning",
    "CompletenessNotGuaranteedWarning",
    "classify",
    "classify_bytes",
    "is_consistent",
    "is_class_satisfiable",
    "is_subclass_of",
    "is_instance_of",
    "instances_of",
    "realize",
    "disjoint_classes",
    "disjoint_object_properties",
    "disjoint_data_properties",
    "object_property_hierarchy",
    "data_property_hierarchy",
    "same_individuals",
    "different_individuals",
    "object_property_values",
    "data_property_values",
    "class_expression_satisfiable",
    "class_expression_entailed_subclass",
    "class_expression_instances",
    "class_expression_satisfiable_result",
    "class_expression_entailed_subclass_result",
    "class_expression_instances_result",
    "ClassExpressionVerdict",
    "ClassExpressionInstances",
    "DroppedAxiomsWarning",
    "dropped_axioms",
    "universal_role_ordinary",
    "data_case_split_risk",
    "consistency_wedge_blocks_reverified",
    "saturation_inverse_cuts",
    "saturation_union_cuts",
    "saturation_count_cuts",
    "unencoded_chain_block_sats",
    "UniversalRoleWarning",
    "DataCaseSplitWarning",
    "NonSimpleOutOfProfileWarning",
    "RustdlError",
    "ParseError",
    "UnsupportedAxiomError",
    "UnknownClassError",
    "materialize_inferred_subclass_axioms",
    "materialize_inferred_class_assertions",
    "materialize_inferred_property_assertions",
    "materialize_inferred_data_property_assertions",
    "materialize_inferred_subobjectproperty_axioms",
    "materialize_inferred_subdataproperty_axioms",
    "materialize_existential_successors",
    "justify",
    "justify_all",
    "justify_result",
    "justify_all_result",
    "Justifications",
    "MinimalityNotGuaranteedWarning",
    "diagnose",
    "repair",
    "render_manchester",
    "prepare",
    "prepare_bytes",
    "PreparedOntology",
    "debug",
    "Diagnosis",
    "Root",
    "Derived",
    "Inconsistency",
]
