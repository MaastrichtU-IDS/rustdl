import rustdl
import pytest


def test_classify_returns_classification(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    result = rustdl.classify(str(fixture))
    assert isinstance(result, rustdl.Classification)
    assert isinstance(result.classes, list)
    assert len(result.classes) > 0


def test_classification_is_subclass(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    result = rustdl.classify(str(fixture))
    # In this fixture: Adult ⊑ Person via direct SubClassOf axiom
    assert result.is_subclass("http://t/Adult", "http://t/Person")


def test_classify_bytes_ofn(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    data = fixture.read_bytes()
    result = rustdl.classify_bytes(data, format="ofn")
    assert "http://t/Adult" in result.classes


def test_classify_unknown_extension_raises(tmp_path):
    bad = tmp_path / "ontology.xyz"
    bad.write_text("Ontology()")
    with pytest.raises(rustdl.ParseError):
        rustdl.classify(str(bad))


def test_subclasses_of(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    result = rustdl.classify(str(fixture))
    # In this fixture: Adult ⊑ Person via direct SubClassOf axiom.
    # subclasses_of(Person) should include Adult (and Person reflexively
    # if the classifier includes the reflexive self-edge).
    subs = result.subclasses_of("http://t/Person")
    assert "http://t/Adult" in subs


def test_superclasses_of(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    result = rustdl.classify(str(fixture))
    sups = result.superclasses_of("http://t/Adult")
    assert "http://t/Person" in sups


def test_completeness_signal_and_warning(fixtures_dir):
    import warnings
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"

    # Default budget on a tiny EL-ish ontology: completes, no warning.
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(fixture))
    assert r.complete is True
    assert r.timed_out_pairs == 0
    assert r.recovered_wedge_timeouts == 0
    assert not any(
        issubclass(w.category, rustdl.IncompleteClassificationWarning) for w in rec
    )


def test_saturation_only_is_complete(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    r = rustdl.classify(str(fixture), saturation_only=True)
    # saturation-only never invokes the tableau, so no pair can time out
    assert r.complete is True
    assert r.timed_out_pairs == 0


def test_unbounded_timeout_accepted(fixtures_dir):
    fixture = fixtures_dir / "datatype" / "datatype_definition.ofn"
    # per_pair_timeout_ms=0 means unbounded — must classify, complete.
    r = rustdl.classify(str(fixture), per_pair_timeout_ms=0)
    assert r.complete is True


def test_wedge_hierarchy_blind_is_its_own_signal(fixtures_dir, monkeypatch):
    # #214: with Layer A off the wedge ignores the role hierarchy. That is
    # reported by `wedge_hierarchy_blind` and warned about, while `complete`
    # keeps meaning "nothing was cut". Fixture: #214's probe t9.
    import warnings
    fixture = str(fixtures_dir / "role_hierarchy_blind.ofn")
    monkeypatch.setenv("RUSTDL_CLASSIFY_ROLE_HIERARCHY", "0")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_hierarchy_blind is True
    assert r.complete is True
    assert sum(
        issubclass(w.category, rustdl.IncompleteClassificationWarning) for w in rec
    ) == 1

    assert not any("vary between runs" in str(w.message) for w in rec)

    # Exercise the warning without relying on a particular clock speed.
    class Recovered:
        recovered_wedge_timeouts = 1

        def __getattr__(self, name):
            return getattr(r, name)

    recovered = Recovered()
    with pytest.warns(rustdl.IncompleteClassificationWarning, match="vary between runs"):
        rustdl._warn_if_incomplete(recovered)

    monkeypatch.setenv("RUSTDL_CLASSIFY_ROLE_HIERARCHY", "1")
    r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_hierarchy_blind is False
    assert "http://ex.org/A" in r.unsatisfiable


def test_tbox_individuals_unseeded_is_its_own_signal(fixtures_dir, monkeypatch):
    # #608: `{b} ⊑ ∃S.{a}` with no ABox. Classify's probes do not seed `b` at the
    # default, so they miss `X ⊑ D` (HermiT and Konclude derive it). That is
    # reported by `tbox_individuals_unseeded` and warned about, while `complete`
    # keeps meaning "nothing was cut". The seeding flag finds the pair.
    import warnings
    fixture = str(fixtures_dir / "tbox_individuals_unseeded_t1.ofn")
    monkeypatch.delenv("RUSTDL_CLASSIFY_TBOX_INDIVIDUALS", raising=False)
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(fixture, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.tbox_individuals_unseeded is True
    assert r.complete is True
    assert r.completeness_guaranteed is False
    assert not r.is_subclass("http://ex/#X", "http://ex/#D")
    assert sum(
        issubclass(w.category, rustdl.IncompleteClassificationWarning)
        and "tbox_individuals_unseeded" in str(w.message)
        for w in rec
    ) == 1

    monkeypatch.setenv("RUSTDL_CLASSIFY_TBOX_INDIVIDUALS", "1")
    r = rustdl.classify(fixture, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.tbox_individuals_unseeded is False
    assert r.is_subclass("http://ex/#X", "http://ex/#D")


def test_wedge_abox_blind_is_its_own_signal(fixtures_dir, monkeypatch):
    # #533: classify's wedge is not given `S(b, a)`, and `X`'s model touches `{a}`,
    # so its trusted `Sat` hides `X ⊑ D` (HermiT and Konclude derive it). That is
    # reported by `wedge_abox_blind` and warned about, while `complete` keeps
    # meaning "nothing was cut". The demotion flag lets the main tableau find it.
    import warnings
    fixture = str(fixtures_dir / "wedge_abox_blind_p1.ofn")
    monkeypatch.delenv("RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE", raising=False)
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(fixture, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_abox_blind is True
    assert r.complete is True
    assert r.completeness_guaranteed is False
    assert sum(
        issubclass(w.category, rustdl.IncompleteClassificationWarning) for w in rec
    ) == 1

    monkeypatch.setenv("RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE", "1")
    r = rustdl.classify(fixture, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_abox_blind is False
    assert r.is_subclass("http://ex/#X", "http://ex/#D")


def test_wedge_clauses_refused_is_its_own_signal(tmp_path, monkeypatch):
    # #353: a clause body the wedge cannot match is reported by
    # `wedge_clauses_refused` and warned about, while `complete` keeps meaning
    # "nothing was cut". With the clausifier's split reverted, the 9-variable
    # body of the sufficient condition below is refused.
    import warnings
    lhs = " ".join(f"ObjectSomeValuesFrom(:s{i} :S{i})" for i in range(1, 9))
    exists = "\n".join(
        f"SubClassOf(:A ObjectSomeValuesFrom(:s{i} :S{i}))" for i in range(1, 9)
    )
    fixture = tmp_path / "wide.ofn"
    fixture.write_text(
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/o>\n"
        "SubClassOf(:B1 :J) SubClassOf(:B2 :J) DisjointClasses(:B1 :B2)\n"
        "SubClassOf(:A ObjectSomeValuesFrom(:q :B1)) "
        "SubClassOf(:A ObjectSomeValuesFrom(:q :B2))\n"
        f"{exists}\n"
        f"SubClassOf(ObjectIntersectionOf({lhs} ObjectMinCardinality(2 :q :J)) :G)\n)\n"
    )
    monkeypatch.setenv("RUSTDL_WEDGE_BODY_DECOMPOSE", "0")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_clauses_refused == 1
    assert r.complete is True
    assert sum(
        issubclass(w.category, rustdl.IncompleteClassificationWarning) for w in rec
    ) == 1

    monkeypatch.delenv("RUSTDL_WEDGE_BODY_DECOMPOSE")
    r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_clauses_refused == 0
    assert r.is_subclass("http://ex.org/A", "http://ex.org/G")


def test_wedge_clauses_deferred_is_its_own_signal(tmp_path):
    # #600: an encoding the classify wedge's clausifier skips (here the
    # antecedent DNF cap: seven binary unions are 2^7 = 128 alternatives, over
    # 64) is reported by `wedge_clauses_deferred` and warned about, while
    # `complete` keeps meaning "nothing was cut".
    import warnings
    ors = " ".join(f"ObjectUnionOf(:L{i} :R{i})" for i in range(7))
    fixture = tmp_path / "dnf.ofn"
    fixture.write_text(
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/o>\n"
        f"SubClassOf(ObjectIntersectionOf({ors}) :D)\n)\n"
    )
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_clauses_deferred > 0
    assert r.complete is True
    assert any(
        issubclass(w.category, rustdl.IncompleteClassificationWarning)
        and "wedge_clauses_deferred" in str(w.message)
        for w in rec
    )

    control = tmp_path / "plain.ofn"
    control.write_text(
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/o>\n"
        "SubClassOf(ObjectIntersectionOf(:L0 ObjectUnionOf(:L1 :R1)) :D)\n)\n"
    )
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(control), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.wedge_clauses_deferred == 0
    assert not any("wedge_clauses_deferred" in str(w.message) for w in rec)


def test_derived_same_undecided_is_its_own_signal(tmp_path, monkeypatch):
    # #354: a candidate individual equality past the probe cap is reported by
    # `derived_same_undecided` and warned about once, while `complete` keeps
    # meaning "nothing was cut". With the cap lifted, the equality is used.
    import warnings
    fixture = tmp_path / "eq.ofn"
    fixture.write_text(
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/o>\n"
        "EquivalentClasses(:C1 ObjectHasValue(:p :a))\n"
        "EquivalentClasses(:C2 ObjectHasValue(:p :b))\n"
        "ClassAssertion(:W :x) SubClassOf(:W ObjectMaxCardinality(1 :f))\n"
        "ObjectPropertyAssertion(:f :x :a) ObjectPropertyAssertion(:f :x :b)\n)\n"
    )
    monkeypatch.setenv("RUSTDL_CLASSIFY_DERIVED_SAME_MAX", "0")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.derived_same_undecided == 1
    assert r.complete is True
    # Counted by message: the fixture's nominals and ABox also raise #533's
    # `wedge_abox_blind` warning, which is a separate signal.
    assert sum(
        issubclass(w.category, rustdl.IncompleteClassificationWarning)
        and "derived_same_undecided" in str(w.message)
        for w in rec
    ) == 1

    monkeypatch.delenv("RUSTDL_CLASSIFY_DERIVED_SAME_MAX")
    r = rustdl.classify(str(fixture), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.derived_same_undecided == 0
    assert r.is_subclass("http://ex.org/C1", "http://ex.org/C2")


def test_matrix_closure_added_pairs_reports_the_recovered_cut(tmp_path, monkeypatch):
    # #448: with A ⊑ B ⊑ C and the pair (A, C) cut by the test hook, the flag-OFF
    # result denies A ⊑ C; the closure (RUSTDL_CLASSIFY_CLOSE_MATRIX, default on)
    # recovers it, counts it, and the timeout warning says so. `complete` stays False either way.
    import warnings
    fixture = tmp_path / "cut.ofn"
    fixture.write_text(
        "Prefix(:=<http://t/>)\nOntology(\n"
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n"
        "Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))\n"
        "SubClassOf(:A :B) SubClassOf(:B :C) SubClassOf(:D ObjectUnionOf(:E :F))\n)\n"
    )
    monkeypatch.setenv("RUSTDL_CLASSIFY_TEST_CUT_PAIRS", "http://t/A http://t/C")
    for flag, added in (("0", 0), ("1", 1)):
        monkeypatch.setenv("RUSTDL_CLASSIFY_CLOSE_MATRIX", flag)
        with warnings.catch_warnings(record=True) as rec:
            warnings.simplefilter("always")
            r = rustdl.classify(str(fixture))
        assert r.matrix_closure_added_pairs == added
        assert r.is_subclass("http://t/A", "http://t/C") is bool(added)
        assert r.complete is False
        msgs = [str(w.message) for w in rec
                if issubclass(w.category, rustdl.IncompleteClassificationWarning)]
        assert any("added back by the transitive closure" in m for m in msgs) is bool(added)


def test_prep_timed_out_is_its_own_signal(tmp_path, monkeypatch):
    # #162: a preparation cut by the global deadline is reported by
    # `prep_timed_out` and warned about once as a cut preparation, not as a
    # timed-out class pair. The ladder is `hard_global_deadline.rs`'s: every
    # `A_i ⊑ C_i` is derived, so a saturation stopped at once reports nothing.
    import warnings
    lines = ["Prefix(:=<http://ex#>)", "Ontology("]
    for i in range(3000):
        lines.append(f"SubClassOf(:A{i} ObjectSomeValuesFrom(:r :B{i}))")
        lines.append(f"SubClassOf(ObjectSomeValuesFrom(:r :B{i}) :C{i})")
    lines.append(")")
    p = tmp_path / "ladder.ofn"
    p.write_text("\n".join(lines))
    monkeypatch.setenv("RUSTDL_PREP_DEADLINE", "1")

    def incomplete_warnings(rec):
        return [
            str(w.message)
            for w in rec
            if issubclass(w.category, rustdl.IncompleteClassificationWarning)
        ]

    # Conversion is let finish, so the cut lands in preparation.
    monkeypatch.setenv("RUSTDL_HARD_GLOBAL_DEADLINE", "1")
    monkeypatch.setenv("RUSTDL_CONVERT_DEADLINE", "0")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(p), global_timeout_ms=1)
    assert r.prep_timed_out is True
    assert r.conversion_timed_out is False
    assert r.complete is False
    assert r.consistency_undetermined is True
    msgs = incomplete_warnings(rec)
    assert len(msgs) == 1 and "preparation" in msgs[0], msgs

    # With the conversion deadline on, conversion is cut too. In Python the
    # budget starts after loading, so parsing does not spend it; the component
    # sort and the first 1,024-component batch do, and every `∃r.B_i ⊑ C_i`
    # sorts after the 3,000 `A_i` axioms, so none is read. One warning, naming
    # conversion.
    monkeypatch.setenv("RUSTDL_CONVERT_DEADLINE", "1")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(p), global_timeout_ms=1)
    assert r.conversion_timed_out is True
    assert r.prep_timed_out is True
    assert r.complete is False
    assert not r.is_subclass("http://ex#A0", "http://ex#C0")
    msgs = incomplete_warnings(rec)
    assert len(msgs) == 1 and "conversion" in msgs[0], msgs

    # No budget: nothing can be cut. (Not "1 ms, hard mode off": whether that
    # bounds saturation depends on host speed, see the #230 review.)
    monkeypatch.delenv("RUSTDL_HARD_GLOBAL_DEADLINE")
    r = rustdl.classify(str(p), global_timeout_ms=0)
    assert r.prep_timed_out is False
    assert r.conversion_timed_out is False
    assert r.is_subclass("http://ex#A0", "http://ex#C0")


# The completeness guarantee (docs/assurance/completeness-guarantee-ledger.md).
# Inline ontologies, unbounded budgets so a loaded host cannot flip them.
_EL = b"""Prefix(:=<http://e#>)
Ontology(
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))
SubClassOf(:A :B) SubClassOf(:B :C)
)"""

_OUT_OF_FRAGMENT = b"""Prefix(:=<http://e#>)
Ontology(
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))
EquivalentClasses(:D ObjectIntersectionOf(:A ObjectComplementOf(:B)))
SubClassOf(:A :B)
)"""

# Pure EL once the unsupported DataAllValuesFrom(xsd:hexBinary) is dropped; the
# input entails A ⊑ E, which classify misses (#246).
_DROPPED = b"""Prefix(:=<http://e#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(
Declaration(DataProperty(:dp)) Declaration(ObjectProperty(:r))
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:E))
SubClassOf(:A ObjectSomeValuesFrom(:r ObjectIntersectionOf(:B DataAllValuesFrom(:dp xsd:hexBinary))))
SubClassOf(ObjectSomeValuesFrom(:r :B) :E)
)"""


def _classify_unbounded(data):
    import warnings
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        return rustdl.classify_bytes(
            data, format="ofn", per_pair_timeout_ms=0, global_timeout_ms=0
        )


def test_completeness_guaranteed_on_pure_el():
    r = _classify_unbounded(_EL)
    assert r.complete is True
    assert r.completeness_guaranteed is True


def test_complete_is_weaker_than_completeness_guaranteed():
    # Nothing timed out, so `complete` is True, but the ontology is out of the
    # fragment where completeness is provable.
    r = _classify_unbounded(_OUT_OF_FRAGMENT)
    assert r.complete is True
    assert r.completeness_guaranteed is False


def test_dropped_axiom_voids_the_guarantee():
    r = _classify_unbounded(_DROPPED)
    assert r.complete is True
    assert not r.is_subclass("http://e#A", "http://e#E")
    assert r.completeness_guaranteed is False


def _unions_ofn(n):
    body = " ".join(f"ObjectUnionOf(:A{k} :B{k})" for k in range(n))
    return (
        "Prefix(:=<http://example.org/d#>)\nOntology(<http://example.org/d>\n"
        f"SubClassOf(:X ObjectIntersectionOf({body}))\n)\n"
    ).encode()


def test_depth_limit_cut_is_warned_as_such(monkeypatch):
    # The shared model (on by default) finds X satisfiable without this search.
    monkeypatch.setenv("RUSTDL_SHARED_MODEL", "0")
    # #288: X's unsat probe needs 280 decision levels, past the tableau's
    # search-depth limit (256): it is cut whatever the per-pair budget, and the
    # warning must say so rather than call it a timeout.
    import warnings
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify_bytes(_unions_ofn(280), format="ofn", per_pair_timeout_ms=20000)
    assert r.complete is False
    assert r.depth_capped_pairs == r.timed_out_pairs >= 1
    msgs = [
        str(w.message)
        for w in rec
        if issubclass(w.category, rustdl.IncompleteClassificationWarning)
    ]
    assert any("search-depth limit" in m for m in msgs), msgs
    assert not any("exceeded the timeout" in m for m in msgs), msgs


_DUP = b"""Prefix(:=<http://ex/#>)
Ontology(<http://ex/o>
Declaration(Class(:C)) Declaration(Class(:D))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
DisjointClasses(:C :C) SubClassOf(:D :C)
DifferentIndividuals(:a :a :b)
)
"""


def test_collapsed_operands_reads_repeats_as_a_set():
    # #538: `DisjointClasses(:C :C)` says nothing (C and D stay satisfiable) and
    # `DifferentIndividuals(:a :a :b)` says only a != b (still consistent).
    r = _classify_unbounded(_DUP)
    assert r.collapsed_operands == (2, 1)
    # #775: a repeated disjoint class withholds the guarantee.
    assert not r.completeness_guaranteed
    assert not r.inconsistent
    assert r.unsatisfiable == []


def test_collapsed_operands_is_zero_without_repeats():
    r = _classify_unbounded(_EL)
    assert r.collapsed_operands == (0, 0)


def test_complex_disjoint_unverified_is_its_own_signal(tmp_path, monkeypatch):
    # #613: with no budget for the full (second-tier) run, the answer is the weaker
    # run's (main's: `D` is not found unsatisfiable), and classify and is_consistent
    # say so through `complex_disjoint_unverified` and a warning.
    import warnings
    body = (
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/o>\n"
        "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))\n"
        "Declaration(ObjectProperty(:r)) Declaration(NamedIndividual(:a))\n"
        "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n{extra}\n)\n"
    )
    tbox = tmp_path / "tbox.ofn"
    tbox.write_text(
        body.format(extra="SubClassOf(:D :A) SubClassOf(:D ObjectAllValuesFrom(:r :B))")
    )
    abox = tmp_path / "abox.ofn"
    abox.write_text(
        body.format(
            extra="ClassAssertion(:A :a) ClassAssertion(ObjectAllValuesFrom(:r :B) :a)"
        )
    )
    monkeypatch.setenv("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "0")
    # Both on by default, and each finds `D` unsatisfiable by itself.
    monkeypatch.setenv("RUSTDL_SHARED_MODEL", "0")
    monkeypatch.setenv("RUSTDL_SAT_INVERSE", "0")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(tbox), per_pair_timeout_ms=0, global_timeout_ms=0)
        assert rustdl.is_consistent(str(abox)) is True
    assert r.complex_disjoint_unverified > 0
    assert "http://ex.org/D" not in r.unsatisfiable
    messages = [str(w.message) for w in rec]
    assert any("complex_disjoint_unverified" in m for m in messages), messages
    assert any("is_consistent" in m and "#613" in m for m in messages), messages

    monkeypatch.delenv("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS")
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        r = rustdl.classify(str(tbox), per_pair_timeout_ms=0, global_timeout_ms=0)
        assert rustdl.is_consistent(str(abox)) is False
    assert r.complex_disjoint_unverified == 0
    assert "http://ex.org/D" in r.unsatisfiable
    assert not any("#613" in str(w.message) for w in rec)


def test_empty_or_cut_off_rdf_is_a_parse_error():
    start = b"""<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
        xmlns:owl="http://www.w3.org/2002/07/owl#">
      <owl:Class rdf:about="http://ex/X"/>"""
    end = b"</rdf:RDF>"
    result = rustdl.classify_bytes(start + end, format="rdf-xml")
    assert "http://ex/X" in result.classes
    for data in (b"", start, start + b"<!-- </rdf:RDF> -->"):
        with pytest.raises(rustdl.ParseError, match="is it cut off"):
            rustdl.classify_bytes(data, format="rdf-xml")
    # Inside a tag, the XML parser itself refuses it.
    with pytest.raises(rustdl.ParseError):
        rustdl.classify_bytes(start + end[:-1], format="rdf-xml")


def test_unmapped_rdf_does_not_certify_partial_ontology(tmp_path):
    data = b"""<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"
        xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#"
        xmlns:owl="http://www.w3.org/2002/07/owl#">
      <owl:Class rdf:about="http://ex/X">
        <rdfs:subClassOf rdf:nodeID="missing"/>
      </owl:Class>
    </rdf:RDF>"""
    with pytest.warns(rustdl.DroppedAxiomsWarning, match="RDF/XML: unmapped triples"):
        result = rustdl.classify_bytes(data, format="rdf-xml")
    assert result.completeness_guaranteed is False
    assert dict(result.dropped)["RDF/XML: unmapped triples"] == 1
    path = tmp_path / "partial.rdf"
    path.write_bytes(data)
    with pytest.warns(rustdl.DroppedAxiomsWarning, match="RDF/XML: unmapped triples"):
        rustdl.class_expression_satisfiable(str(path), "<http://ex/X>")


def test_scoped_xml_base(fixtures_dir):
    base = fixtures_dir / "owx-base"
    result = rustdl.classify_bytes((base / "fp-nested.owx").read_bytes(), format="owx")
    assert result.unsatisfiable == []
    assert result.is_subclass("http://ex.org/sub#A", "http://ex.org/B")
    assert not result.is_subclass("http://ex.org/root#A", "http://ex.org/B")
    path = str(base / "miss-nested.owx")
    assert rustdl.classify(path).unsatisfiable == ["http://ex.org/sub#A"]
    assert not rustdl.class_expression_satisfiable(path, "<http://ex.org/sub#A>")


def test_absolute_iri_with_matching_prefix(fixtures_dir):
    base = fixtures_dir / "owx-absolute"
    result = rustdl.classify_bytes((base / "fp-collision.owx").read_bytes(), format="owx")
    assert result.unsatisfiable == []
    assert result.is_subclass("urn:example:A", "http://ex.org/B")
    path = str(base / "miss-collision.owx")
    assert rustdl.classify(path).unsatisfiable == ["urn:example:A"]
    assert not rustdl.class_expression_satisfiable(path, "u:A")


@pytest.mark.parametrize(("fixture", "prefix"), [("accent", "éa"), ("japan", "猫aa"), ("single", "é")])
def test_unicode_prefix_query(fixtures_dir, fixture, prefix):
    path = fixtures_dir / "owx-unicode" / f"{fixture}-miss-short.owx"
    result = rustdl.classify_bytes(path.read_bytes(), format="owx")
    assert result.unsatisfiable == ["http://ex.org/u/A"]
    assert not rustdl.class_expression_satisfiable(str(path), f"{prefix}:A")


@pytest.mark.parametrize("kind,suffix", [("hash", "#"), ("q", "?"), ("rel", "/u/"), ("empty", "/")])
def test_relative_namespace(fixtures_dir, kind, suffix):
    path = fixtures_dir / "owx-relative" / f"{kind}-miss-relative.owx"
    result = rustdl.classify_bytes(path.read_bytes(), format="owx")
    assert result.unsatisfiable == [f"http://ex.org/o{suffix}A"]
    assert not rustdl.class_expression_satisfiable(str(path), "pr:A")


@pytest.mark.parametrize(
    ("fixture", "empty"),
    [("redundant-base", "http://ex.org/ou/A"), ("std-prefix", "http://ex.org/o#A"), ("ent", None)],
)
def test_owx_base_rule(fixtures_dir, fixture, empty):
    path = fixtures_dir / "owx-rule" / f"{fixture}.owx"
    expected = [empty] if empty else []
    assert rustdl.classify(str(path)).unsatisfiable == expected
    assert rustdl.classify_bytes(path.read_bytes(), format="owx").unsatisfiable == expected


def test_logical_ontology_annotations(fixtures_dir):
    base = fixtures_dir / "rdf-header"
    result = rustdl.classify_bytes((base / "sub.rdf").read_bytes(), format="rdf-xml")
    assert result.is_subclass("http://e/o", "http://e/o#B")
    key = "RDF/XML: unresolved logical ontology annotations"
    with pytest.warns(rustdl.DroppedAxiomsWarning, match=key):
        partial = rustdl.classify(str(base / "unclear.rdf"))
    assert not partial.completeness_guaranteed
    assert dict(partial.dropped)[key] == 1


def test_who_reasons_with_inverse_roles_by_default(tmp_path, monkeypatch):
    # In the saturation. The bound of one context is told by whoever reaches it.
    src = tmp_path / "inverse.ofn"
    src.write_text(
        "Prefix(:=<http://ex/#>)\nOntology(<http://ex/o>\n"
        "Declaration(ObjectProperty(:r)) Declaration(Class(:A)) Declaration(Class(:B))\n"
        "Declaration(Class(:D)) Declaration(Class(:F)) Declaration(Class(:T))\n"
        "SubClassOf(:A ObjectSomeValuesFrom(:r :T)) SubClassOf(:B ObjectSomeValuesFrom(:r :T))\n"
        "SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) :D)\n"
        "SubClassOf(ObjectSomeValuesFrom(:r :D) :F)\n)\n"
    )
    onto, a, f = str(src), "http://ex/#A", "http://ex/#F"

    def told(call):
        before = rustdl.saturation_inverse_cuts()[0]
        call()
        return rustdl.saturation_inverse_cuts()[0] > before

    classify = [lambda: rustdl.classify(onto), lambda: rustdl.is_consistent(onto)]
    queries = [
        lambda: rustdl.is_subclass_of(onto, a, f),
        lambda: rustdl.is_class_satisfiable(onto, a),
        lambda: rustdl.realize(onto),
    ]
    monkeypatch.setenv("RUSTDL_SAT_INVERSE_MAX", "1")
    monkeypatch.delenv("RUSTDL_SAT_INVERSE", raising=False)
    assert [told(c) for c in classify + queries] == [True, True, False, False, False]
    monkeypatch.setenv("RUSTDL_SAT_INVERSE", "1")
    assert all(told(c) for c in classify + queries)
    monkeypatch.setenv("RUSTDL_SAT_INVERSE", "0")
    assert not any(told(c) for c in classify + queries)
