"""``RUSTDL_UNREAD_ROLES=1``: what a result says about the axioms that were left out."""

import warnings

import pytest

import rustdl

OFN = """
Prefix(:=<http://t/>)
Ontology(<http://t/o>
  SubClassOf(:A ObjectSomeValuesFrom(:r :B))
  SubClassOf(:N ObjectUnionOf(:N1 :N2))
)
"""


@pytest.fixture
def path(tmp_path, monkeypatch):
    monkeypatch.delenv("RUSTDL_SHARED_MODEL", raising=False)
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES_MIN", "1")
    p = tmp_path / "t.ofn"
    p.write_text(OFN)
    return str(p)


def test_off(path, monkeypatch):
    monkeypatch.delenv("RUSTDL_UNREAD_ROLES", raising=False)
    r = rustdl.classify(path, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_existentials is None
    assert r.unread_fillers_undecided == 0


def test_undecided_filler_warns(path, monkeypatch):
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES", "1")
    with pytest.warns(
        rustdl.IncompleteClassificationWarning, match="RUSTDL_UNREAD_ROLES=1 left out 1 axiom"
    ):
        r = rustdl.classify(path, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_existentials == (1, False)
    assert r.unread_fillers_undecided == 1
    assert not r.completeness_guaranteed


def test_decided_filler_is_silent(path, monkeypatch):
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES", "1")
    monkeypatch.setenv("RUSTDL_SHARED_MODEL", "1")
    with warnings.catch_warnings():
        warnings.filterwarnings("error", message=".*RUSTDL_UNREAD_ROLES")
        r = rustdl.classify(path, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_fillers_undecided == 0


def test_default_deadline_keeps_all_axioms(path, monkeypatch):
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES", "1")
    r = rustdl.classify(path)
    assert r.unread_existentials == (0, False)
    assert r.unread_fillers_undecided == 0
