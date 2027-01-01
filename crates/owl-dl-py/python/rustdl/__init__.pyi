"""Type stubs for rustdl — sound OWL 2 DL (SROIQ) reasoner. See __init__.py."""

from collections.abc import Mapping
from typing import Optional

from . import examples as examples

__version__: str

# ── result types ────────────────────────────────────────────────────────────

class Classification:
    """Result of `classify` — the computed subsumption hierarchy."""

    @property
    def classes(self) -> list[str]:
        """Every declared class IRI."""
        ...
    @property
    def unsatisfiable(self) -> list[str]:
        """Classes proved equivalent to owl:Nothing."""
        ...
    @property
    def inconsistent(self) -> bool:
        """True iff the ontology is inconsistent (every class unsatisfiable)."""
        ...
    @property
    def timed_out_pairs(self) -> int:
        """Number of class pairs and per-class unsat probes cut without a verdict
        (a deadline, the node cap, the decision-depth limit, a `NoVerdict` or a
        tail skip)."""
        ...
    @property
    def depth_capped_pairs(self) -> int:
        """Of `timed_out_pairs`, the probes cut by the tableau's search-depth
        limit rather than a timeout; a larger timeout does not recover them."""
        ...
    @property
    def no_verdict_pairs(self) -> int:
        """Of `timed_out_pairs`, probes with NO deadline that ended in
        `NoVerdict` (#462): an internal limit, likely a reasoner bug (#449).
        A `NoVerdict` on a probe with a deadline is the routine search-depth
        cut (`depth_capped_pairs`), not counted here."""
        ...
    @property
    def recovered_wedge_timeouts(self) -> int:
        """Pairs the main tableau decided after the wedge ran out of time.
        On such inputs the result can vary with timing. Diagnostic only."""
        ...
    @property
    def complete(self) -> bool:
        """True iff no class pair or per-class unsat probe was cut (a deadline,
        the node cap, the decision-depth limit, a `NoVerdict` or a tail skip). `True` does NOT mean
        no entailment is missing: that is the stronger `completeness_guaranteed`.
        See also `wedge_hierarchy_blind`: a result can be `complete` (nothing cut)
        and still miss entailments."""
        ...
    @property
    def completeness_guaranteed(self) -> bool:
        """True iff the hierarchy is guaranteed complete (no missed
        subsumptions): pure EL, nothing cut, no `wedge_hierarchy_blind`, no
        `wedge_abox_blind`, no `tbox_individuals_unseeded`, no
        `wedge_clauses_refused`, no `derived_same_undecided`, no
        `consistency_undetermined`, no dropped axiom, no
        `universal_role_ordinary` (#543) and no `data_case_split_risk` (#589).
        Stronger than `complete`, which only says nothing was cut."""
        ...
    @property
    def collapsed_operands(self) -> tuple[int, int]:
        """`(axioms, vacuous)`: n-ary axioms that repeated an operand, and those
        of them left with one operand (#538). The operands are a set (OWL 2
        Structural Specification §2.1): `DisjointClasses(:C :C)` says nothing.
        The same counts as in `classify --json`'s `collapsed_operands`. A repeated
        class in `DisjointClasses` or `DisjointUnion` makes `completeness_guaranteed`
        false, since some reasoners read it as empty (#775)."""
        ...
    @property
    def prep_timed_out(self) -> bool:
        """True iff the global deadline ran out during preparation, so only a
        partial saturation closure is reported and consistency was not fully
        checked (#162). Implies `complete is False`."""
        ...
    @property
    def conversion_timed_out(self) -> bool:
        """True iff, with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the global deadline
        ran out during conversion, so only part of the ontology was read and
        axioms past the cut were neither reasoned over nor counted as dropped
        (#162). Implies `prep_timed_out`."""
        ...
    @property
    def consistency_undetermined(self) -> bool:
        """True iff the inconsistency pre-check reached no verdict (#162), or
        classify's consistency probe was admitted and gave up (#446), or
        `saturation_only=True` ran on an input that is not pure EL, where only
        the saturation closure looked for a clash (#539). So
        `inconsistent is False` means "no clash found", not "proven
        consistent"."""
        ...
    @property
    def universal_role_ordinary(self) -> bool:
        """True iff the ontology uses a universal role where its semantics could
        change the hierarchy (#543); rustdl treats it as an ordinary property, so an
        entailment may be missing. Voids `completeness_guaranteed`. `classify` emits
        `UniversalRoleWarning`."""
        ...
    @property
    def data_case_split_risk(self) -> bool:
        """True iff some data range may need reasoning by cases over its values,
        which rustdl does not do (#589): a range that is not a single value meets
        another range of its datatype without a seeded subsumption into it, so an
        entailment such as `C ⊑ E` from `C ⊑ ∃d.{1,2}`, `hasValue(d,1) ⊑ E` and
        `hasValue(d,2) ⊑ E` may be missing. Voids `completeness_guaranteed`.
        `classify` emits `DataCaseSplitWarning`. `False` when the ontology is
        proved inconsistent."""
        ...
    @property
    def nonsimple_out_of_profile(self) -> int:
        """How many axioms restrict a non-simple property (transitive or
        chain-derived) outside OWL 2 DL (#692). rustdl reasons with them, but its
        saturator does not merge on such a functional property, so an entailment may
        be missing. Non-zero voids `completeness_guaranteed`; `classify` emits
        `NonSimpleOutOfProfileWarning`."""
        ...
    @property
    def dropped(self) -> dict[str, int]:
        """The axioms conversion could not represent and dropped, kind → count
        (#597); empty when none. Every reported subsumption holds, but one may be
        missing. Voids `completeness_guaranteed`. `classify` emits
        `DroppedAxiomsWarning`. Reported even when the ontology is proved
        inconsistent. Since #722 a kind ending in `approximated (string facet →
        xsd:string)` is an axiom kept in a weaker form (a facet-restricted
        `xsd:string` widened to `xsd:string` where that is sound); it voids the
        guarantee the same way."""
        ...
    @property
    def relies_on_trusted_consistency(self) -> bool:
        """True iff `inconsistent is False` rests on a consistency-wedge model
        that no main-tableau run verified (#429). Not a give-up; `classify`
        emits `TrustedConsistencyWarning`."""
        ...
    @property
    def wedge_hierarchy_blind(self) -> bool:
        """True iff the wedge ran without role-hierarchy matching (Layer A
        off) over a non-trivial role hierarchy, so entailments needing
        sub-role, inverse or symmetric reasoning may be missing (#214)."""
        ...
    @property
    def string_check_incomplete(self) -> int:
        """Distinct check-time string-language products the check budget
        (`RUSTDL_STRING_CHECK_WORK`) cut (#722 stage 3b), each a datatype clash
        that may be missing. Non-zero makes `completeness_guaranteed` false;
        `complete` is unaffected (no pair was cut)."""
        ...
    @property
    def wedge_abox_blind(self) -> bool:
        """True iff classify trusted a wedge model that touches a nominal
        while some ABox fact did not apply in it (not given to the classify
        wedge, or given for an individual the model lacks), so a
        subsumption or an unsatisfiable class that depends on an individual's
        facts may be missing (#533). Near-universal on input with both a
        nominal and an ABox."""
        ...
    @property
    def tbox_individuals_unseeded(self) -> bool:
        """True iff some classify probe did not instantiate an individual
        named in a TBox nominal that has no ABox fact
        (`RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` off, the default), so a subsumption
        or an unsatisfiable class that follows from what the TBox says about it
        may be missing (#608)."""
        ...
    @property
    def wedge_clauses_refused(self) -> int:
        """How many clauses the wedge cannot match. A refused clause never
        fires, so entailments that need it may be missing (#353)."""
        ...
    @property
    def wedge_clauses_deferred(self) -> int:
        """The classify wedge clausifier's deferral events (#600): encodings of
        the input's axioms it skipped, so entailments that need them may be
        missing. One axiom can count more than once."""
        ...
    @property
    def complex_disjoint_unverified(self) -> int:
        """Class pairs and probes whose verdict rests on a run without the complex
        DisjointClasses / DisjointUnion encodings, because the run with them was
        cut (#613), so entailments they cause may be missing."""
        ...
    @property
    def derived_same_undecided(self) -> int:
        """How many candidate individual equalities classify did not decide,
        so entailments that need them may be missing (#354)."""
        ...
    @property
    def unread_existentials(self) -> tuple[int, bool] | None:
        """Where `classify` has no global time limit (`global_timeout_ms` 0 or None):
        `(left_out, full_run)`, how many axioms `A ⊑ ∃r.F` were left out because
        nothing reads them, and whether the whole ontology was classified after all,
        because a class they refer to is empty or was not shown to have a member.
        Axioms that were put back because their class turned out empty do not count
        as left out. `(0, False)` if nothing was left out, as always under the
        default limit of 60 s; `None` with `RUSTDL_UNREAD_ROLES=0` and with
        `saturation_only`."""
        ...
    @property
    def matrix_closure_added_pairs(self) -> int:
        """How many pairs the transitive closure of the recorded relation added
        (#448, `RUSTDL_CLASSIFY_CLOSE_MATRIX`, default on): pairs recorded
        "not subsumed" that recorded subsumptions imply, and pairs that follow from an
        edge reversed between two singleton classes (#775). Each is sound; `complete`
        is unchanged. 0 when the closure is off (`=0`)."""
        ...
    def is_subclass(self, sub: str, sup: str) -> bool:
        """True iff `sub ⊑ sup` is entailed."""
        ...
    def equivalent_classes(self, cls: str) -> list[str]:
        """Classes equivalent to `cls`."""
        ...
    def direct_subsumers(self, cls: str) -> list[str]:
        """Direct (Hasse-parent) super-classes of `cls`."""
        ...
    def subclasses_of(self, cls: str) -> list[str]:
        """All D with D ⊑ cls (reflexive + proper)."""
        ...
    def superclasses_of(self, cls: str) -> list[str]:
        """All D with cls ⊑ D (reflexive + proper)."""
        ...
    def __repr__(self) -> str: ...

class IncompleteClassificationWarning(UserWarning):
    """Emitted when the hierarchy may be missing subsumptions (sound but
    possibly incomplete): a pair or probe was cut (`complete` is False), the wedge ran without
    role-hierarchy matching (`Classification.wedge_hierarchy_blind`), the
    wedge refused clauses (`Classification.wedge_clauses_refused`), or
    candidate individual equalities went undecided
    (`Classification.derived_same_undecided`)."""

class IncompleteQueryWarning(UserWarning):
    """Emitted by the budgeted inferred queries (`disjoint_classes`,
    `same_individuals`, `different_individuals`, `object_property_values`)
    when the per-pair budget/probe was exhausted (sound but possibly
    incomplete).

    #510: when an instance probe was cut by the tableau's decision-depth limit
    (`is_instance_of`, `instances_of`, `class_expression_instances`, `realize`, the
    two realize-backed `materialize_*` calls, and the explanation calls' instance
    checks), the message says so: a longer `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or a
    larger node cap does not help there, and `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` (the
    deadline-free probe, with no time limit) may. When a deadline or the node cap cut
    an `is_instance_of` probe after it had hit that limit (#510 C: early abandon off,
    or a loaded host), the message says both remedies may help."""

class DirectTypesUnverifiedWarning(UserWarning):
    """Emitted by `realize` when two most-specific types of an individual could
    not be compared, so a listed type may be a superclass of another (#388). Not
    an `IncompleteQueryWarning`: no type is missing."""

class WitnessPruneWarning(UserWarning):
    """Emitted by `realize`, `materialize_inferred_class_assertions` and
    `materialize_existential_successors` when the pseudo-model prune answered
    "not a type" from a witness with a known reason to lack an entailed type
    (#387). A type may be missing although no probe was cut. Its absence means
    no known reason for loss, not a guarantee."""

class StructuralGapWarning(UserWarning):
    """Emitted by the structural property queries (`object_property_hierarchy`,
    `data_property_hierarchy`, `disjoint_object_properties`,
    `disjoint_data_properties`, `data_property_values` and the matching
    `materialize_inferred_*` functions) when the ontology has constructs they do
    not reason with (#389, #390). Not an `IncompleteQueryWarning`: no budget was
    cut."""

class TrustedConsistencyWarning(UserWarning):
    """Emitted when an answer rests on a consistency verdict the wedge found but
    did not prove: by `is_consistent` for that verdict itself (#392), and by
    `is_class_satisfiable`, `is_subclass_of`, `class_expression_satisfiable` and
    `class_expression_entailed_subclass` when the answer was computed without the
    ABox on its strength (#401), and by `object_property_hierarchy` /
    `data_property_hierarchy` (#732), `disjoint_object_properties`,
    `disjoint_data_properties` and the `materialize_inferred_*` property functions
    (#739) when their consistency decision rests on it. Not an
    `IncompleteQueryWarning`: nothing was cut."""

class CompletenessNotGuaranteedWarning(UserWarning):
    """Emitted by `diagnose` and `debug` (#752) when the ontology is consistent and its
    list of unsatisfiable classes is not guaranteed complete (the classification under
    it trusts the hypertableau's unvalidated `Sat`, #661, or the input is outside the
    fragment where the answer is proven complete). Every class returned is
    unsatisfiable; one not returned may be too. Not an `IncompleteQueryWarning`:
    nothing was cut.

    #674: also emitted by every per-query function (`is_consistent`,
    `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`, `instances_of`,
    `class_expression_*`, `realize`, the hierarchy, disjointness, property-value and
    `materialize_*` calls except `materialize_inferred_subclass_axioms`; 24 in all, listed
    in `tests/python/test_unencoded_chain_blocks.py`) when the call added to `unencoded_chain_block_sats()`
    (#712): a main-tableau model rested on a pair block in a context whose role chains
    the #671 encoding did not cover. The model is not proven, so a "satisfiable", a
    "not entailed", a missing instance or a "consistent" may be a miss.
    """

class DroppedAxiomsWarning(UserWarning):
    """Conversion dropped axioms it could not represent, so the engine reasoned over
    a strictly weaker KB: what the answer entails holds, but an entailment may be
    missing. Not an `IncompleteQueryWarning`: nothing was cut. Emitted by every
    query (#597): `classify` / `classify_bytes` (`Classification.dropped`), the
    class-expression queries and their `*_result` forms (#552, the query
    expression's drops included), `PreparedOntology.justify` / `justify_all`
    (`PreparedOntology.dropped`) and every other path-taking query (`debug` once),
    even when the KB is proved inconsistent. The path-taking queries take the drops
    from the query's own parse (no second parse). Behaviour change: before
    #597 only the class-expression queries warned, so under `-W error` the others
    now raise on an ontology with dropped axioms."""

class ConsistencyUndeterminedWarning(UserWarning):
    """Emitted when a positive answer's KB consistency stayed undetermined (#369),
    so it may be the vacuous answer of an inconsistent KB: by
    `is_class_satisfiable` ("unsatisfiable"), `is_subclass_of` (entailed),
    `is_instance_of`,
    `instances_of`, `same_individuals`, `different_individuals`, the
    `class_expression_*` queries, `object_property_values`,
    `data_property_values`, and the property hierarchies (#732), the property
    disjointness queries and the `materialize_inferred_*` property functions (#739:
    their bounded consistency decision gave up). Not an
    `IncompleteQueryWarning`: nothing was cut."""

class Root(Mapping[str, object]):
    iri: str
    justification: tuple[str, ...]
    repairs: tuple[tuple[str, ...], ...]
    derives: tuple[str, ...]
    minimal: bool
    """#625: `justification` is guaranteed minimal (see `Justifications.minimal`)."""
    def to_dict(self) -> dict: ...

class Derived(Mapping[str, object]):
    iri: str
    roots: tuple[str, ...]
    def to_dict(self) -> dict: ...

class Inconsistency(Mapping[str, object]):
    justification: tuple[str, ...]
    repairs: tuple[tuple[str, ...], ...]
    minimal: bool
    """#625: `justification` is guaranteed minimal (see `Justifications.minimal`)."""
    def to_dict(self) -> dict: ...

class Justifications(Mapping[str, object]):
    """#625: a justification query's answer and its signals. `minimal[i]`: the
    ontology is EL/Horn (`in_fragment`), no subset probe gave up (`incomplete`) and
    the saturation-only oracle was not used (`saturation_oracle`); `False` means not
    guaranteed. It does not cover `relies_on_trusted_consistency` (#429).
    `enumeration_complete`: no justification is known to be missing (for a single
    query, `False` only when none was found on a give-up; for `justify_all_result`,
    nothing gave up, no saturation-only oracle, every one minimal, and fewer than
    `max` found)."""
    justifications: tuple[tuple[str, ...], ...]
    minimal: tuple[bool, ...]
    enumeration_complete: bool
    incomplete: bool
    relies_on_trusted_consistency: bool
    depth_capped: bool
    data_values_undecided: bool
    probe_dropped: tuple[tuple[str, int], ...]
    saturation_oracle: bool
    in_fragment: bool
    def to_dict(self) -> dict: ...

class MinimalityNotGuaranteedWarning(UserWarning):
    """#625: a returned justification is not guaranteed minimal (the ontology is
    outside EL/Horn, or the saturation-only oracle ran); for `justify_all`, a
    justification may also be missing. One per call; `debug` warns once. New in
    #625: under `-W error` these functions now raise where they were silent."""

class Diagnosis(Mapping[str, object]):
    consistent: bool
    unsatisfiable: tuple[str, ...]
    roots: tuple[Root, ...]
    derived: tuple[Derived, ...]
    inconsistency: Optional[Inconsistency]
    def to_dict(self) -> dict: ...

# ── exceptions ──────────────────────────────────────────────────────────────

class RustdlError(Exception):
    """Base exception for all rustdl errors."""

class ParseError(RustdlError):
    """OWL parser failure."""

class UnsupportedAxiomError(RustdlError):
    """An axiom uses a construct rustdl does not support."""

class UnknownClassError(RustdlError):
    """A queried IRI is not a declared class in the ontology."""

# ── core reasoning ──────────────────────────────────────────────────────────

def classify(
    path: str,
    *,
    per_pair_timeout_ms: int = 100,
    global_timeout_ms: int = 60000,
    saturation_only: bool = False,
    global_deadline_ms: int | None = None,
) -> Classification:
    """Classify the ontology at `path` (format auto-detected from the
    extension: ``.ofn`` | ``.owx`` | ``.owl`` | ``.rdf`` | ``.omn``).

    Bounded by default: ``per_pair_timeout_ms`` caps each ``sub ⊓ ¬sup``
    pair and ``global_timeout_ms`` caps the TOTAL wall (the backstop against
    wine-class hangs). Cutting is sound (no false subsumptions; real ones may
    be missing — check ``Classification.complete`` / ``.timed_out_pairs``).
    Set either to ``0`` to disable that bound; both ``0`` ⇒ unbounded/complete.
    ``global_deadline_ms`` is a deprecated alias for ``global_timeout_ms``."""
    ...

def classify_bytes(
    data: bytes,
    *,
    format: str,
    per_pair_timeout_ms: int = 100,
    global_timeout_ms: int = 60000,
    saturation_only: bool = False,
    global_deadline_ms: int | None = None,
) -> Classification:
    """Like `classify`, from in-memory bytes with explicit `format`
    (one of ``"ofn"``, ``"owx"``, ``"rdf-xml"``, ``"omn"``).
    ``global_deadline_ms`` is a deprecated alias for ``global_timeout_ms``."""
    ...

def is_consistent(path: str) -> bool:
    """True iff the ontology is consistent. A give-up (no clash found within
    budget) returns `True` and emits `IncompleteQueryWarning`. A `True` resting
    only on the wedge's unproved model emits `TrustedConsistencyWarning` (#392)."""
    ...

def is_class_satisfiable(path: str, class_iri: str) -> bool:
    """True iff `class_iri` is satisfiable (not ⊑ ⊥). If the probe gave up (node
    cap), returns `True` and emits `IncompleteQueryWarning`. Raises `RustdlError`
    on a KB found inconsistent (#428), except for `owl:Thing`, which is the
    consistency check; emits `ConsistencyUndeterminedWarning` on an
    "unsatisfiable" whose KB consistency stayed undetermined. A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    ...

def is_subclass_of(path: str, sub: str, sup: str) -> bool:
    """True iff `sub ⊑ sup` is entailed. If the probe gave up (node cap),
    returns `False` and emits `IncompleteQueryWarning`. Raises `RustdlError` on a
    KB found inconsistent (#428), except for `owl:Thing ⊑ owl:Nothing`, which is
    the consistency check; emits `ConsistencyUndeterminedWarning` on an entailed
    answer whose KB consistency stayed undetermined. A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    ...

def is_instance_of(path: str, class_iri: str, individual_iri: str) -> bool:
    """True iff `individual_iri` is an instance of `class_iri`. If the probe was
    cut, returns `False` and emits `IncompleteQueryWarning`. A decision-depth cut (or a
    budget cut after a depth-limit hit, #510 C) is first retried on the deep path (`RUSTDL_INSTANCE_DEPTH_FALLBACK_MS`, #510). A
    probe that ended in NoVerdict on an internal limit (likely a reasoner bug, #449) raises
    `RustdlError` instead (#493). A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    ...

def instances_of(path: str, class_iri: str) -> list[str]:
    """Named individuals entailed to be instances of `class_iri`. Emits
    `IncompleteQueryWarning` when a probe was cut (members may be missing); for
    a probe that ended in NoVerdict on an internal limit (likely a reasoner bug,
    #449) the warning says so, and the members are still returned (#493)."""
    ...

def realize(path: str) -> dict[str, list[str]]:
    """Map each named individual to its most-specific entailed types. Emits
    `IncompleteQueryWarning` when an instance probe was cut, and
    `DirectTypesUnverifiedWarning` when two most-specific types could not be
    compared, and `WitnessPruneWarning` when the pseudo-model prune may have
    dropped an entailed type. A probe that ended in NoVerdict on an internal
    limit (likely a reasoner bug, #449) is reported by `IncompleteQueryWarning`
    with that text; the types are still returned (#493)."""
    ...

# ── inferred disjointness ───────────────────────────────────────────────────

def disjoint_classes(path: str) -> list[tuple[str, str]]:
    """Entailed disjoint named-class pairs (C ⊓ D unsatisfiable). Bounded by a
    1s per-pair deadline; emits `IncompleteQueryWarning` if the budget was
    exhausted."""
    ...

def disjoint_object_properties(path: str) -> list[tuple[str, str]]:
    """Told-disjoint object property pairs. Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores."""
    ...

def disjoint_data_properties(path: str) -> list[tuple[str, str]]:
    """Told-disjoint data property pairs. Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores."""
    ...

# ── inferred property hierarchy ─────────────────────────────────────────────

def object_property_hierarchy(path: str) -> tuple[list[list[str]], list[tuple[str, str]]]:
    """(equivalent_groups, direct_subsumptions) for object properties. Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores. Raises
    `RustdlError` if the ontology is inconsistent; emits
    `ConsistencyUndeterminedWarning` when its consistency could not be decided, or
    `TrustedConsistencyWarning` when it rests on the consistency wedge's unverified
    model (#732)."""
    ...

def data_property_hierarchy(path: str) -> tuple[list[list[str]], list[tuple[str, str]]]:
    """(equivalent_groups, direct_subsumptions) for data properties. Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores. Raises
    `RustdlError` if the ontology is inconsistent; emits
    `ConsistencyUndeterminedWarning` when its consistency could not be decided, or
    `TrustedConsistencyWarning` when it rests on the consistency wedge's unverified
    model (#732)."""
    ...

# ── inferred same/different individuals ─────────────────────────────────────

def same_individuals(path: str) -> list[list[str]]:
    """Groups of individuals proven equal (asserted + functional-forced + entailed).
    Bounded by a 1s per-pair deadline; emits `IncompleteQueryWarning` whenever any
    extension probe beyond the seed ran, or conversion dropped an axiom (#579: the
    seed is complete only for the converted axioms)."""
    ...

def different_individuals(path: str) -> list[tuple[str, str]]:
    """Pairs of individuals proven distinct ({a}⊓{b} unsatisfiable). Bounded by a
    1s per-pair deadline; emits `IncompleteQueryWarning` if the budget was
    exhausted."""
    ...

# ── inferred property values ────────────────────────────────────────────────

def object_property_values(path: str) -> list[tuple[str, str, str]]:
    """Inferred object property values (subject, property, object) over named
    individuals, with those that SWRL rules derive (each one proved; at most 10,000
    are tried, for at most a minute). Bounded by a 1s per-pair deadline; emits `IncompleteQueryWarning`
    if the budget was exhausted, an axiom fell outside the edge-complete whitelist,
    the bounded extension ran, or conversion dropped an axiom (#579)."""
    ...

def data_property_values(path: str) -> list[tuple[str, str, str, str, str]]:
    """Inferred data property values (subject, property, lexical, datatype, lang).

    `lang` is the language tag for `rdf:langString` values and EMPTY otherwise.
    It is part of the literal's IDENTITY, not decoration: `"bonjour"@fr` and
    `"bonjour"@de` are distinct literals. Until issue #72 the tag was dropped
    before dedup, which merged such rows and lost an assertion outright when
    they shared a subject.

    Structural; emits `StructuralGapWarning` when the ontology has constructs it
    ignores.
    """
    ...

# ── complex class-expression queries ────────────────────────────────────────

def class_expression_satisfiable(path: str, ce: str) -> bool:
    """True iff the Manchester-syntax class expression `ce` is satisfiable
    w.r.t. the ontology at `path` (resolved against the ontology's own prefix
    map). If the probe gave up (node cap), returns `True` and emits
    `IncompleteQueryWarning`; an answer off pure EL does not warn. Emits
    `DroppedAxiomsWarning` when conversion dropped axioms (#552). A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    ...

def class_expression_entailed_subclass(path: str, sub_ce: str, sup_ce: str) -> bool:
    """True iff `sub_ce ⊑ sup_ce` is entailed w.r.t. the ontology at `path`
    (Manchester-syntax class expressions, resolved against the ontology's own
    prefix map). If the probe gave up (node cap), returns `False` and emits
    `IncompleteQueryWarning`; an answer off pure EL does not warn. Emits
    `DroppedAxiomsWarning` when conversion dropped axioms (#552). A positive answer whose consistency check's own probe stalled (likely a
    reasoner bug, #449) also emits `IncompleteQueryWarning` with that text (#493)."""
    ...

def class_expression_instances(path: str, ce: str) -> list[str]:
    """Named individuals provably in the Manchester-syntax class expression
    `ce` w.r.t. the ontology at `path` (resolved against the ontology's own
    prefix map). Emits `IncompleteQueryWarning` when an instance probe was cut
    (members may be missing; those returned are sound); an answer off pure EL
    does not warn. Emits `DroppedAxiomsWarning` when conversion dropped axioms
    (#552)."""
    ...

class ClassExpressionVerdict(Mapping[str, object]):
    """#552: a class-expression satisfiability or subsumption verdict and its
    signals, named as the Rust `CeVerdict` accessors (the CLI's `--json` names the
    answer `satisfiable` / `entailed`). Immutable and hashable:
    `dropped` is `(kind, count)` pairs sorted by kind; `dict(r.dropped)` maps them."""
    holds: bool
    incomplete: bool
    completeness_guaranteed: bool
    relies_on_trusted_consistency: bool
    consistency_undetermined: bool
    no_verdict: bool
    dropped: tuple[tuple[str, int], ...]
    universal_role_ordinary: bool
    data_case_split_risk: bool
    def to_dict(self) -> dict: ...

class ClassExpressionInstances(Mapping[str, object]):
    """#552: a class-expression instance query's members and its signals, named as
    the Rust `CeInstances` accessors (the CLI names the members `instances`).
    Immutable and hashable, as `ClassExpressionVerdict`."""
    individuals: tuple[str, ...]
    incomplete: bool
    completeness_guaranteed: bool
    consistency_undetermined: bool
    no_verdict: bool
    depth_capped: bool
    dropped: tuple[tuple[str, int], ...]
    universal_role_ordinary: bool
    data_case_split_risk: bool
    def to_dict(self) -> dict: ...

def class_expression_satisfiable_result(path: str, ce: str) -> ClassExpressionVerdict:
    """`class_expression_satisfiable` with its signals (#552). `completeness_guaranteed`:
    the answer came off the pure-EL fast path, nothing gave up, nothing was dropped,
    and the KB's consistency is decided and not trusted. `dropped`: the kinds the
    conversion dropped, the query expression's included. Same warnings."""
    ...

def class_expression_entailed_subclass_result(
    path: str, sub_ce: str, sup_ce: str
) -> ClassExpressionVerdict:
    """`class_expression_entailed_subclass` with its signals (#552). Same warnings."""
    ...

def class_expression_instances_result(path: str, ce: str) -> ClassExpressionInstances:
    """`class_expression_instances` with its signals (#552). `completeness_guaranteed`:
    the list came off the realize saturation fast path, no probe was cut, nothing was
    dropped, and the KB's consistency was checked and decided. Same warnings."""
    ...

# ── conversion diagnostics ──────────────────────────────────────────────────

class UniversalRoleWarning(UserWarning): ...
class DataCaseSplitWarning(UserWarning): ...
class NonSimpleOutOfProfileWarning(UserWarning): ...

def universal_role_ordinary(path: str, role_level: bool = False) -> bool:
    """True iff the ontology at `path` uses a universal role where rustdl's
    ordinary-property reading can miss entailments (#543). Every path-taking query
    emits `UniversalRoleWarning` when this holds. `role_level=True` also counts a
    property above `owl:topObjectProperty` (it relates every pair of individuals) and
    a property disjointness with a universal member (#624), whose role consequences
    the role-level functions (property values and hierarchy, property disjointness,
    same/different individuals, the property materializers) do not list; those
    functions warn on this flag."""
    ...

def data_case_split_risk(path: str) -> bool:
    """True iff some data range in the ontology at `path` may need reasoning rustdl does
    not do, so a negative answer or a missing entailment may be wrong; positive answers
    are sound. For example (#589): a range that is not a single value meets another
    range of its datatype without a seeded subsumption into it, on a data property where
    a split can matter. It is also set for `DisjointDataProperties` over data roles
    (#645) and for a plain, language-tagged or complement filter beside a qualified
    count on one property (#651). Every path-taking query emits `DataCaseSplitWarning`
    when this holds (the role-level functions too: the flag has no role-level form)."""
    ...

def consistency_wedge_blocks_reverified() -> int:
    """How many consistency-wedge models this process did not trust because their graph
    held a non-equality block (#661), and so decided again on the main tableau. Cumulative
    over the process. A main-tableau model makes `consistent` verified; a give-up keeps
    the wedge's answer, with `relies_on_trusted_consistency` set."""
    ...

def unencoded_chain_block_sats() -> int:
    """How many main-tableau models this process built on a pair block in a context with
    role chains the #671 encoding does not cover (#712). Such a model is not proven (see
    `unencoded_chain_block_sats` in `rustdl classify --json`): a "satisfiable" may be a
    miss, and
    `is_consistent` reports `relies_on_trusted_consistency` on it. Cumulative over the
    process. Where the encoding fell back only on its state cap, `is_consistent`,
    `is_class_satisfiable`, `is_subclass_of` and the `class_expression_*` satisfiability
    and subsumption queries retry it with minimised automata (#674), so they count only
    what that retry cannot encode; `classify` and `realize` keep the fallback."""
    ...

def saturation_inverse_cuts() -> tuple[int, int]:
    """How often the saturation's reasoning with inverse roles stopped early in this process: at
    one of its bounds, and at a deadline. By default only classification and the consistency
    check have it; `RUSTDL_SAT_INVERSE=1` turns it on for every query (see
    `saturation_inverse_cuts` in `rustdl classify --json`). What it derived is entailed;
    more may follow from inverse roles. Cumulative over the process, and `(0, 0)` with `RUSTDL_SAT_INVERSE=0`."""
    ...

def saturation_union_cuts() -> tuple[int, int, int]:
    """How often `RUSTDL_SAT_UNION=1` did less than it can in this process: stopped at a bound,
    at a deadline, or split unions for the classes only, not for their successors, because the
    ontology is too large (see `saturation_union_cuts` in `rustdl classify --json`). What it
    derived is entailed. Cumulative over the process, and `(0, 0, 0)` without the flag."""
    ...

def saturation_count_cuts() -> int:
    """How many saturations in this process stopped at a bound while they counted the
    provably distinct successors of a class (see `saturation_count_cuts` in `rustdl classify
    --json`). What they derived is entailed. Cumulative over the process."""
    ...

def dropped_axioms(path: str) -> dict[str, int]:
    """Kinds and counts of axioms conversion could not represent (a sound
    under-approximation)."""
    ...

# ── inference materialization ───────────────────────────────────────────────

def materialize_inferred_subclass_axioms(path: str) -> list[tuple[str, str]]:
    """Every entailed (sub, sup) class-subsumption pair, read off `classify`. Emits
    the same `IncompleteClassificationWarning`s as `classify`."""
    ...

def materialize_inferred_class_assertions(path: str) -> list[tuple[str, str]]:
    """A (class, individual) pair for each most-specific entailed type, as `realize`
    reports them (not every entailed type). Emits `IncompleteQueryWarning` when a
    probe was cut, `DirectTypesUnverifiedWarning` when a listed type may be a
    superclass of another, and `WitnessPruneWarning` when the pseudo-model prune
    may have dropped a type."""
    ...

def materialize_inferred_property_assertions(path: str) -> list[tuple[str, str, str]]:
    """Inferred object property assertions (subject, property, object) over named
    individuals, without those that SWRL rules derive (`StructuralGapWarning` when rules
    were applied). Emits `ConsistencyUndeterminedWarning` (#369)."""
    ...

def materialize_inferred_data_property_assertions(
    path: str,
) -> list[tuple[str, str, str, str, str]]:
    """Inferred data property assertions (subject, property, lexical, datatype, lang). Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores."""
    ...

def materialize_inferred_subobjectproperty_axioms(path: str) -> list[tuple[str, str]]:
    """Inferred object property subsumption pairs (sub, sup). Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores."""
    ...

def materialize_inferred_subdataproperty_axioms(path: str) -> list[tuple[str, str]]:
    """Inferred data property subsumption pairs (sub, sup). Structural; emits
    `StructuralGapWarning` when the ontology has constructs it ignores."""
    ...

def materialize_existential_successors(path: str) -> list[tuple[str, str, str, str]]:
    """Entailed existential successors as (subject, property, witness_blank, filler_class)
    — a blank-node representation of entailed `a : ∃R.C` (not ground triples). Emits
    `IncompleteQueryWarning` when a probe of the `realize` run underneath was cut, and
    `WitnessPruneWarning` when its pseudo-model prune may have dropped a type."""
    ...

# ── explanation & debugging ─────────────────────────────────────────────────

def justify(path: str, query: list[str]) -> list[str]:
    """One justification (Manchester axioms) for `query` (e.g. ["unsat", c] /
    ["subclass", s, t] / ["inconsistent"]): a set of axioms that entails it, minimal
    when the ontology is EL/Horn and nothing below gave up. Emits
    `IncompleteQueryWarning` when a reasoner check gave up, and
    `MinimalityNotGuaranteedWarning` (#625)."""
    ...

def justify_result(path: str, query: list[str]) -> Justifications:
    """`justify` with its `minimal` flag and signals (#625). Same warnings."""
    ...

def justify_all(path: str, query: list[str], max: int = 10) -> list[list[str]]:
    """Up to `max` justifications for `query` (see `justify`). Emits
    `IncompleteQueryWarning` when a reasoner check gave up (justifications may
    also be missing), and `MinimalityNotGuaranteedWarning` (#625)."""
    ...

def justify_all_result(path: str, query: list[str], max: int = 10) -> Justifications:
    """`justify_all` with one `minimal` flag each and `enumeration_complete`
    (#625). Same warnings."""
    ...

def diagnose(path: str) -> tuple[bool, list[str], list[tuple[str, list[str]]]]:
    """(consistent, root_unsat_iris, [(derived_iri, [root_iri, ...]), ...]).
    Emits `IncompleteQueryWarning` when a reasoner check under it gave up
    (a class's unsatisfiability check, or the consistency check of an
    all-classes-unsatisfiable ontology), and `CompletenessNotGuaranteedWarning`
    (#752) when the list of unsatisfiable classes is not guaranteed complete."""
    ...

def repair(path: str, query: list[str], max: int = 10) -> list[list[str]]:
    """Minimal axiom-removal sets (Manchester) that break `query`, each verified.
    Emits `IncompleteQueryWarning` when a reasoner check gave up: an empty list
    may then mean unknown, and repairs may be missing. Emits `DataCaseSplitWarning`
    with the numbers of the repairs that are not certain."""
    ...

def render_manchester(path: str) -> list[str]:
    """Every logical axiom of the ontology at `path` as Manchester strings."""
    ...

class PreparedOntology:
    """A loaded ontology with per-ontology justification state precomputed once
    (parse + axiom split + fragment classification). Reuse it to justify many
    queries without re-doing that full-ontology work on each call. Use it from
    the thread that created it."""
    @property
    def universal_role_ordinary(self) -> bool:
        """True iff the ontology uses a universal role where rustdl's
        ordinary-property reading can miss entailments (#543); `justify` and
        `justify_all` then emit `UniversalRoleWarning`."""
        ...
    @property
    def data_case_split_risk(self) -> bool:
        """True iff some data range may need reasoning by cases over its values,
        which rustdl does not do (#589); `justify` and `justify_all` then emit
        `DataCaseSplitWarning`."""
        ...
    @property
    def dropped(self) -> dict[str, int]:
        """The axioms conversion dropped, kind → count (#597); empty when none.
        `justify` and `justify_all` then emit `DroppedAxiomsWarning`: a
        justification may be missing."""
        ...
    def justify(self, query: list[str]) -> list[str]:
        """One justification for `query` (see `rustdl.justify`). Emits
        `IncompleteQueryWarning` and `MinimalityNotGuaranteedWarning` (#625)."""
        ...
    def justify_result(self, query: list[str]) -> Justifications:
        """`justify` with its `minimal` flag and signals (#625)."""
        ...
    def justify_all(self, query: list[str], max: int = 10) -> list[list[str]]:
        """Up to `max` justifications for `query` (see `rustdl.justify_all`)."""
        ...
    def justify_all_result(self, query: list[str], max: int = 10) -> Justifications:
        """`justify_all` with one `minimal` flag each and `enumeration_complete`
        (#625)."""
        ...

def prepare(path: str) -> PreparedOntology:
    """Load the ontology at `path` and precompute its justification state."""
    ...

def prepare_bytes(data: bytes, *, format: str) -> PreparedOntology:
    """Like `prepare`, from in-memory bytes (`format`: "ofn"|"owx"|"rdf-xml"|"omn")."""
    ...

def debug(path: str) -> Diagnosis:
    """One-call ontology diagnosis: consistency + root/derived unsat +
    per-root justifications + repairs. Emits `diagnose`'s warnings, including
    `CompletenessNotGuaranteedWarning` (#752)."""
    ...
