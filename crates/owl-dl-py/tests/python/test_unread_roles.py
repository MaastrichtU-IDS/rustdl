"""``RUSTDL_UNREAD_ROLES``, on by default: what a result says about the axioms that were left out."""

import pytest

import rustdl

OFN = """
Prefix(:=<http://t/>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://t/o>
  SubClassOf(:A ObjectSomeValuesFrom(:r :B))
  SubClassOf(:B :C)
  %s
)
"""


@pytest.fixture
def write(tmp_path, monkeypatch):
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES_MIN", "1")
    monkeypatch.delenv("RUSTDL_UNREAD_ROLES", raising=False)

    def _write(more=""):
        p = tmp_path / "t.ofn"
        p.write_text(OFN % more)
        return str(p)

    return _write


def test_off(write, monkeypatch):
    monkeypatch.setenv("RUSTDL_UNREAD_ROLES", "0")
    r = rustdl.classify(write(), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_existentials is None


def test_left_out(write):
    r = rustdl.classify(write(), per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_existentials == (1, False)
    assert r.completeness_guaranteed


def test_empty_filler(write):
    path = write("SubClassOf(:C owl:Nothing)")
    r = rustdl.classify(path, per_pair_timeout_ms=0, global_timeout_ms=0)
    assert r.unread_existentials == (1, True)


def test_default_deadline_keeps_all_axioms(write):
    assert rustdl.classify(write()).unread_existentials == (0, False)


def test_saturation_only(write):
    assert rustdl.classify(write(), saturation_only=True).unread_existentials is None
