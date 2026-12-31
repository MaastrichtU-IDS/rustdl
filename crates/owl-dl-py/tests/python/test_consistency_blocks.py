"""#661: `is_consistent` decides a consistency-wedge model with a non-equality block on the
main tableau, and `consistency_wedge_blocks_reverified()` counts it (process-wide).

`pair2_abox` is inconsistent (HermiT); its control, without `∃S.X ⊑ ⊥`, is consistent and
has the same block, so the main tableau verifies it and no trust warning is raised.

With the parent-label guard on (#754, the default) the wedge finds `pair2_abox`'s clash
itself, and so does the check of its models (#896), so the tests of the block check turn both
off.
"""
import os
import warnings

import rustdl

BASE = """Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/pair2_abox_py>
Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:B))
Declaration(Class(:D1)) Declaration(Class(:D2)) Declaration(Class(:X))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) Declaration(ObjectProperty(:T))
SubClassOf(:Q :P) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(:T ObjectUnionOf(:D1 :D2)))
SubClassOf(ObjectSomeValuesFrom(:T :D1) :B) SubClassOf(ObjectSomeValuesFrom(:T :D2) :B)
SubClassOf(ObjectSomeValuesFrom(:R :B) :X)
{extra}
Declaration(NamedIndividual(:a)) ClassAssertion(:Q :a)
)
"""


def _run(tmp_path, extra):
    p = tmp_path / "o.ofn"
    p.write_text(BASE.format(extra=extra))
    before = rustdl.consistency_wedge_blocks_reverified()
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        result = rustdl.is_consistent(str(p))
    trusted = [w for w in caught if issubclass(w.category, rustdl.TrustedConsistencyWarning)]
    return result, rustdl.consistency_wedge_blocks_reverified() - before, trusted


def test_the_defaults_find_the_inconsistency(tmp_path, monkeypatch):
    for k in [k for k in os.environ if k.startswith("RUSTDL_")]:
        monkeypatch.delenv(k)
    result, _, _ = _run(tmp_path, "SubClassOf(ObjectSomeValuesFrom(:S :X) owl:Nothing)")
    assert result is False


def test_a_subset_block_is_not_trusted(tmp_path, monkeypatch):
    for k in [k for k in os.environ if k.startswith("RUSTDL_")]:
        monkeypatch.delenv(k)
    monkeypatch.setenv("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0")
    monkeypatch.setenv("RUSTDL_WEDGE_DISTRUST_INVALID", "0")
    result, counted, _ = _run(tmp_path, "SubClassOf(ObjectSomeValuesFrom(:S :X) owl:Nothing)")
    assert result is False
    assert counted >= 1


def test_the_consistent_control_is_verified(tmp_path, monkeypatch):
    for k in [k for k in os.environ if k.startswith("RUSTDL_")]:
        monkeypatch.delenv(k)
    result, counted, trusted = _run(tmp_path, "")
    assert result is True
    assert counted >= 1
    assert trusted == [], [str(w.message) for w in trusted]


def test_the_check_off_counts_nothing(tmp_path, monkeypatch):
    monkeypatch.setenv("RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS", "0")
    monkeypatch.setenv("RUSTDL_WEDGE_EQUAL_PARENT_LABELS", "0")
    monkeypatch.setenv("RUSTDL_WEDGE_DISTRUST_INVALID", "0")
    result, counted, _ = _run(tmp_path, "SubClassOf(ObjectSomeValuesFrom(:S :X) owl:Nothing)")
    assert counted == 0
    assert result is True, "the pre-#661 trusted reading, with the check off"
