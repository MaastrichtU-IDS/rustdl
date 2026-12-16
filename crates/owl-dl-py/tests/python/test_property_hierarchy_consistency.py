"""#732: `object_property_hierarchy` / `data_property_hierarchy` raise on an
inconsistency only the wedge or the main tableau finds, and emit
`ConsistencyUndeterminedWarning` when the bounded consistency decision gives up.
The flags are read on every call, so `monkeypatch` suffices.
"""
import warnings

import pytest

import rustdl

HEAD = """Prefix(:=<http://ex/#>)
Ontology(<http://ex/t>
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:D))
  Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))
  Declaration(DataProperty(:p)) Declaration(DataProperty(:q))
  Declaration(NamedIndividual(:i))
  SubObjectPropertyOf(:s :r) SubDataPropertyOf(:q :p)
  DisjointClasses(:A :D)
"""

# `i` is in `A ⊔ B` and in `D`; with `B` also disjoint from `D` that is inconsistent,
# which the cheap guard does not see (HermiT and Konclude: inconsistent).
UNION = "  ClassAssertion(ObjectUnionOf(:A :B) :i) ClassAssertion(:D :i)\n"
CLASH = UNION + "  DisjointClasses(:B :D)\n"

FUNCS = ["object_property_hierarchy", "data_property_hierarchy"]
EXPECTED = {
    "object_property_hierarchy": [("http://ex/#s", "http://ex/#r")],
    "data_property_hierarchy": [("http://ex/#q", "http://ex/#p")],
}


@pytest.fixture(autouse=True)
def _clean_env(monkeypatch):
    for k in (
        "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY",
        "RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS",
    ):
        monkeypatch.delenv(k, raising=False)


def _onto(tmp_path, body):
    p = tmp_path / "o.ofn"
    p.write_text(HEAD + body + ")\n")
    return str(p)


def _call(name, path):
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        result = getattr(rustdl, name)(path)
    return result, [w.category for w in caught]


def _many():
    # 500 `r(x, y)`, `x : ∀r.A`, `y : B`: consistent, too large to decide in 1 ms.
    return "".join(
        f"  ObjectPropertyAssertion(:r :x{k} :y{k}) "
        f"ClassAssertion(ObjectAllValuesFrom(:r :A) :x{k}) ClassAssertion(:B :y{k})\n"
        for k in range(500)
    )


@pytest.mark.parametrize("name", FUNCS)
def test_an_inconsistency_past_the_guard_raises(tmp_path, name):
    with pytest.raises(rustdl.RustdlError, match="inconsistent"):
        getattr(rustdl, name)(_onto(tmp_path, CLASH))


@pytest.mark.parametrize("name", FUNCS)
def test_a_consistent_kb_answers_without_an_undetermined_warning(tmp_path, name):
    (_groups, direct), cats = _call(name, _onto(tmp_path, UNION))
    assert direct == EXPECTED[name]
    assert rustdl.ConsistencyUndeterminedWarning not in cats


@pytest.mark.parametrize("name", FUNCS)
def test_a_give_up_warns_and_keeps_the_hierarchy(tmp_path, monkeypatch, name):
    monkeypatch.setenv("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS", "1")
    (_groups, direct), cats = _call(name, _onto(tmp_path, _many()))
    assert direct == EXPECTED[name]
    assert rustdl.ConsistencyUndeterminedWarning in cats


@pytest.mark.parametrize("name", FUNCS)
def test_the_flag_off_restores_the_old_answer(tmp_path, monkeypatch, name):
    monkeypatch.setenv("RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY", "0")
    (_groups, direct), cats = _call(name, _onto(tmp_path, CLASH))
    assert direct == EXPECTED[name]
    assert rustdl.ConsistencyUndeterminedWarning not in cats


@pytest.mark.parametrize("name", FUNCS)
def test_a_trusted_wedge_sat_warns_as_consistent_does(tmp_path, monkeypatch, name):
    # `UNION` is consistent on the consistency wedge's model alone, which
    # `is_consistent` reports as trusted too; with the wedge off nothing is trusted.
    monkeypatch.delenv("RUSTDL_WEDGE_CONSISTENCY", raising=False)
    path = _onto(tmp_path, UNION)
    (_groups, direct), cats = _call(name, path)
    assert direct == EXPECTED[name]
    assert rustdl.TrustedConsistencyWarning in cats
    monkeypatch.setenv("RUSTDL_WEDGE_CONSISTENCY", "0")
    (_groups, direct), cats = _call(name, path)
    assert direct == EXPECTED[name]
    assert rustdl.TrustedConsistencyWarning not in cats
