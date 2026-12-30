"""Tests for the Python explanation/debugging surface + materialize re-exports."""
import warnings

import pytest

import rustdl

BROKEN = """Prefix(:=<http://ex/#>)
Ontology(
  Declaration(Class(:A)) Declaration(Class(:Bad)) Declaration(Class(:SubBad))
  SubClassOf(:Bad ObjectIntersectionOf(:A ObjectComplementOf(:A)))
  SubClassOf(:SubBad :Bad)
)
"""


def _write(tmp_path, text, name="o.ofn"):
    p = tmp_path / name
    p.write_text(text)
    return str(p)


# Regression: the materialize_* / explain functions must be reachable as rustdl.X
# (this is the missing __init__ re-export bug that shipped silently).
def test_reexports_present():
    for name in [
        "materialize_inferred_property_assertions",
        "materialize_inferred_data_property_assertions",
        "materialize_inferred_subobjectproperty_axioms",
        "materialize_inferred_subdataproperty_axioms",
        "materialize_existential_successors",
        "justify",
        "justify_all",
        "diagnose",
        "repair",
        "debug",
    ]:
        assert hasattr(rustdl, name), f"rustdl.{name} not exported"
        assert name in rustdl.__all__, f"{name} missing from __all__"


def test_justify(tmp_path):
    p = _write(tmp_path, BROKEN)
    ax = rustdl.justify(p, ["unsat", "http://ex/#Bad"])
    assert ax, "expected a non-empty justification"
    assert any("Bad" in a for a in ax)


def test_prepare_reexports():
    for name in ["prepare", "prepare_bytes", "PreparedOntology"]:
        assert hasattr(rustdl, name), f"rustdl.{name} not exported"
        assert name in rustdl.__all__, f"{name} missing from __all__"


def test_prepared_justify_matches_free_function(tmp_path):
    # A PreparedOntology reused across queries must give the same justification
    # as the one-shot rustdl.justify().
    p = _write(tmp_path, BROKEN)
    onto = rustdl.prepare(p)
    prepared = onto.justify(["unsat", "http://ex/#Bad"])
    cold = rustdl.justify(p, ["unsat", "http://ex/#Bad"])
    assert prepared, "expected a non-empty justification"
    assert sorted(prepared) == sorted(cold)


def test_prepare_bytes():
    onto = rustdl.prepare_bytes(BROKEN.encode(), format="ofn")
    ax = onto.justify(["unsat", "http://ex/#Bad"])
    assert any("Bad" in a for a in ax)


def test_diagnose(tmp_path):
    p = _write(tmp_path, BROKEN)
    consistent, roots, derived = rustdl.diagnose(p)
    assert consistent is True
    assert "http://ex/#Bad" in roots
    assert any(d == "http://ex/#SubBad" for (d, _) in derived)


def test_repair(tmp_path):
    p = _write(tmp_path, BROKEN)
    reps = rustdl.repair(p, ["unsat", "http://ex/#Bad"], 10)
    assert reps and all(isinstance(r, list) for r in reps)


def test_debug_consistent_with_unsat(tmp_path):
    p = _write(tmp_path, BROKEN)
    d = rustdl.debug(p)
    assert isinstance(d, rustdl.Diagnosis)
    # attribute API
    assert d.consistent is True
    assert "http://ex/#Bad" in d.unsatisfiable
    bad = next(r for r in d.roots if r.iri == "http://ex/#Bad")
    assert bad.justification and bad.repairs
    assert "http://ex/#SubBad" in bad.derives
    # back-compat dict API
    assert d["consistent"] is True
    assert any(r["iri"] == "http://ex/#Bad" for r in d["roots"])


def test_debug_coherent(tmp_path):
    p = _write(tmp_path, "Prefix(:=<http://ex/#>)\nOntology(Declaration(Class(:A)))\n")
    d = rustdl.debug(p)
    assert d.consistent is True
    assert d.unsatisfiable == ()
    assert d["unsatisfiable"] == ()


def test_materialize_property_assertions(tmp_path):
    p = _write(tmp_path, """Prefix(:=<http://ex/#>)
Ontology(
  Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
  Declaration(ObjectProperty(:hasParent)) Declaration(ObjectProperty(:hasAncestor))
  SubObjectPropertyOf(:hasParent :hasAncestor)
  ObjectPropertyAssertion(:hasParent :a :b)
)
""")
    triples = rustdl.materialize_inferred_property_assertions(p)
    assert ("http://ex/#a", "http://ex/#hasAncestor", "http://ex/#b") in triples


# #520: justify / repair on a query whose class or individual has no Declaration used to
# raise "IRI not in ontology" when the search tested a subset without the entity's axioms.
UNDECLARED = """Prefix(:=<http://ex/#>)
Ontology(<http://ex/o>
SubClassOf(:A :B)
SubClassOf(:B :C)
ClassAssertion(:A :a)
)
"""


def test_justify_and_repair_an_undeclared_instance_query(tmp_path):
    p = _write(tmp_path, UNDECLARED)
    q = ["instance", "http://ex/#a", "http://ex/#C"]
    ax = rustdl.justify(p, q)
    assert len(ax) == 3, ax
    assert len(rustdl.repair(p, q)) == 3
    # The prepared justifier (one vocabulary for every query) agrees.
    assert sorted(rustdl.prepare(p).justify(q)) == sorted(ax)


def test_an_undeclared_typo_is_still_an_error(tmp_path):
    p = _write(tmp_path, UNDECLARED)
    # The binding raises RustdlError with the missing IRI as its message.
    with pytest.raises(rustdl.RustdlError, match="Typo"):
        rustdl.justify(p, ["instance", "http://ex/#a", "http://ex/#Typo"])


def test_repair_that_leaves_a_data_range_is_not_certain(tmp_path):
    # Without either axiom about U, the values 0 and 1 of c still clash through W.
    onto = tmp_path / "cases.ofn"
    onto.write_text(
        """Prefix(:=<http://ex/#>) Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
        Ontology(<http://ex/o> ClassAssertion(:A :c) SubClassOf(:A :C) SubClassOf(:A :B)
        DataPropertyRange(:d DataOneOf("0"^^xsd:integer "1"^^xsd:integer))
        SubClassOf(ObjectIntersectionOf(:C DataMaxCardinality(2 :d)) :U)
        SubClassOf(:U DataSomeValuesFrom(:d DataOneOf("2"^^xsd:integer)))
        SubClassOf(:W ObjectComplementOf(:B)) SubClassOf(:C DataMinCardinality(2 :d))
        SubClassOf(DataSomeValuesFrom(:d DataOneOf("0"^^xsd:integer "7"^^xsd:integer)) :W))"""
    )
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        repairs = rustdl.repair(str(onto), ["inconsistent"])
    assert repairs
    texts = [str(w.message) for w in caught if w.category is rustdl.DataCaseSplitWarning]
    assert any("not certain" in t for t in texts), texts
