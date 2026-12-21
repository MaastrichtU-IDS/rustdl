"""#739: the six property surfaces (`disjoint_object_properties`,
`disjoint_data_properties` and the four `materialize_inferred_*` property functions)
decide the KB's consistency as `object_property_hierarchy` does (#732/#736): the
cheap guard, then the bounded decision, on an empty answer too. On 0.6's light route
each of #732's wedge-only inconsistencies below gave an answer (often empty) with no
warning on at least one surface. `RUSTDL_PROPERTY_CONSISTENCY=0` restores that route.

Verdicts: W1-W8 and `lp3_tbox` are inconsistent, N1 consistent (HermiT and Konclude);
the `_T` / `_A` payloads only add axioms over fresh names.
"""
import warnings
from pathlib import Path

import pytest

import rustdl

FIXTURES = Path(__file__).resolve().parents[3] / "owl-dl-cli" / "tests" / "fixtures"

HEAD = """Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:t))
Declaration(DataProperty(:p))
Declaration(NamedIndividual(:i)) Declaration(NamedIndividual(:j))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubObjectPropertyOf(:s :r)
"""

INCONSISTENT = {
    "W1_union": "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) "
    "DisjointClasses(:A :D) DisjointClasses(:B :D)",
    "W2_forall": "ObjectPropertyAssertion(:r :i :j) ClassAssertion(ObjectAllValuesFrom(:r :A) :i) "
    "ClassAssertion(:D :j) DisjointClasses(:A :D)",
    "W3_atmost": "ClassAssertion(ObjectMaxCardinality(1 :r) :i) ObjectPropertyAssertion(:r :i :a) "
    "ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
    "W4_tbox_union": "SubClassOf(:C ObjectUnionOf(:A :B)) SubClassOf(:A :D) SubClassOf(:B :D) "
    "DisjointClasses(:C :D) ClassAssertion(:C :i)",
    "W5_neg_tbox": "SubClassOf(:A ObjectComplementOf(:B)) ClassAssertion(:A :i) ClassAssertion(:B :i)",
    "W6_data344": 'ClassAssertion(DataMaxCardinality(1 :p DataOneOf("1"^^xsd:integer '
    '"2"^^xsd:integer)) :i) DataPropertyAssertion(:p :i "1"^^xsd:integer) '
    'DataPropertyAssertion(:p :i "2"^^xsd:integer)',
    "W7_func_obj": "FunctionalObjectProperty(:r) ObjectPropertyAssertion(:r :i :a) "
    "ObjectPropertyAssertion(:r :i :b) DifferentIndividuals(:a :b)",
    "W8_tbox_only_nom": "SubClassOf(owl:Thing ObjectUnionOf(:A :B)) DisjointClasses(:A :D) "
    "DisjointClasses(:B :D) SubClassOf(owl:Thing :D)",
}
N1 = "ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i) DisjointClasses(:A :D)"

# `_T`: a non-empty answer on every structural surface, no individual; `_A`: plus one
# object and one data assertion. Fresh names only.
T = """Declaration(DataProperty(:zp)) Declaration(DataProperty(:zq))
Declaration(DataProperty(:zp2)) Declaration(DataProperty(:zp3))
Declaration(ObjectProperty(:zr2)) Declaration(ObjectProperty(:zr3))
Declaration(ObjectProperty(:zs)) Declaration(ObjectProperty(:zr))
SubObjectPropertyOf(:zs :zr) SubDataPropertyOf(:zq :zp)
DisjointObjectProperties(:zr2 :zr3) DisjointDataProperties(:zp2 :zp3)
"""
A = T + """Declaration(NamedIndividual(:zx1)) Declaration(NamedIndividual(:zx2))
ObjectPropertyAssertion(:zs :zx1 :zx2) DataPropertyAssertion(:zq :zx1 "v")
"""
PAYLOADS = {"": "", "_T": T, "_A": A}

SURFACES = [
    "materialize_inferred_property_assertions",
    "materialize_inferred_data_property_assertions",
    "materialize_inferred_subobjectproperty_axioms",
    "materialize_inferred_subdataproperty_axioms",
    "disjoint_object_properties",
    "disjoint_data_properties",
]


@pytest.fixture(autouse=True)
def _clean_env(monkeypatch):
    for k in (
        "RUSTDL_PROPERTY_CONSISTENCY",
        "RUSTDL_PROPERTY_CONSISTENCY_MS",
        "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY",
        "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS",
    ):
        monkeypatch.delenv(k, raising=False)


def _write(tmp_path, name, body, payload):
    p = tmp_path / f"{name}.ofn"
    p.write_text(HEAD + body + "\n" + payload + ")\n")
    return str(p)


def _lp3(tmp_path, payload):
    src = (FIXTURES / "prophier" / "lp3_tbox.ofn").read_text()
    assert src.rstrip().endswith(")")
    p = tmp_path / "lp3_tbox.ofn"
    # The payload's names are in `:`, which is `http://ex/#` here: still fresh.
    p.write_text(src.rstrip()[:-1] + payload + ")\n")
    return str(p)


def _call(name, path):
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        result = getattr(rustdl, name)(path)
    return result, {w.category for w in caught}


CASES = [(n, s) for n in INCONSISTENT for s in PAYLOADS] + [("lp3_tbox", s) for s in PAYLOADS]


@pytest.mark.parametrize(("case", "suffix"), CASES)
@pytest.mark.parametrize("surface", SURFACES)
def test_an_inconsistent_kb_raises_on_every_surface(tmp_path, case, suffix, surface, monkeypatch):
    if case == "lp3_tbox":
        # Keep the tableau's live-node cap and remove the wall-clock cutoff.
        monkeypatch.setenv("RUSTDL_PROPERTY_CONSISTENCY_MS", "0")
        path = _lp3(tmp_path, PAYLOADS[suffix])
    else:
        path = _write(tmp_path, case, INCONSISTENT[case], PAYLOADS[suffix])
    with pytest.raises(rustdl.RustdlError, match="nconsistent"):
        _call(surface, path)


@pytest.mark.parametrize("suffix", list(PAYLOADS))
@pytest.mark.parametrize("surface", SURFACES)
def test_a_consistent_kb_answers_and_trusts_as_is_consistent_does(tmp_path, suffix, surface):
    """N1 is consistent on a trusted wedge `Sat`: the surface warns exactly when
    `is_consistent` does, and never that consistency is undetermined."""
    path = _write(tmp_path, "N1", N1, PAYLOADS[suffix])
    ok, consistent_cats = _call("is_consistent", path)
    assert ok
    _, cats = _call(surface, path)
    assert rustdl.ConsistencyUndeterminedWarning not in cats
    assert (rustdl.TrustedConsistencyWarning in cats) == (
        rustdl.TrustedConsistencyWarning in consistent_cats
    )


@pytest.mark.parametrize("flag", ["RUSTDL_PROPERTY_CONSISTENCY", "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY"])
def test_the_flag_off_restores_the_light_route(tmp_path, monkeypatch, flag):
    """=0 (either name) is 0.6's route: on W1 with no payload, five surfaces answer
    empty, unchecked and unwarned (#739's miss); the sub-object-property closure is
    non-empty (`s ⊑ r`), so the light check runs and its wedge finds the clash."""
    monkeypatch.setenv(flag, "0")
    path = _write(tmp_path, "W1_union", INCONSISTENT["W1_union"], "")
    for surface in SURFACES:
        if surface == "materialize_inferred_subobjectproperty_axioms":
            with pytest.raises(rustdl.RustdlError, match="nconsistent"):
                _call(surface, path)
            continue
        result, cats = _call(surface, path)
        assert result == [], surface
        assert rustdl.ConsistencyUndeterminedWarning not in cats, surface


def test_an_undecided_empty_answer_warns(tmp_path, monkeypatch):
    """Empty answers are decided too: with a 1 ms budget a consistent KB too large to
    decide in it (`test_property_hierarchy_consistency`'s shape) warns on an empty
    answer, which the light route never checked."""
    monkeypatch.setenv("RUSTDL_PROPERTY_CONSISTENCY_MS", "1")
    many = "".join(
        f"ObjectPropertyAssertion(:t :x{k} :y{k}) "
        f"ClassAssertion(ObjectAllValuesFrom(:t :A) :x{k}) ClassAssertion(:B :y{k})\n"
        for k in range(500)
    )
    path = _write(tmp_path, "many", "DisjointClasses(:A :D)", many)
    result, cats = _call("disjoint_object_properties", path)
    assert result == []
    assert rustdl.ConsistencyUndeterminedWarning in cats


STRING_COUNT = """Prefix(:=<http://e/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://e/sci739_py>
Declaration(DataProperty(:p)) Declaration(NamedIndividual(:x))
ClassAssertion(DataMinCardinality(677 :p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{2}")) :x)
)
"""


@pytest.mark.parametrize("surface", SURFACES)
def test_a_string_check_cut_warns_on_every_surface(tmp_path, monkeypatch, surface):
    """#739 after #737 (#722 stage 3b): at the default budget the decision finds the
    string-count clash; at one work unit the check is cut and the surface says so."""
    p = tmp_path / "sci.ofn"
    p.write_text(STRING_COUNT)
    with pytest.raises(rustdl.RustdlError, match="nconsistent"):
        _call(surface, str(p))
    monkeypatch.setenv("RUSTDL_STRING_CHECK_WORK", "1")
    with pytest.warns(rustdl.IncompleteQueryWarning, match="RUSTDL_STRING_CHECK_WORK"):
        getattr(rustdl, surface)(str(p))
