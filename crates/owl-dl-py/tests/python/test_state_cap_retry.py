"""#674: where the #671 encoding falls back on its state cap, the per-query functions retry
it with minimised automata, as the CLI's `sat`/`subclass`/`sat-expr`/... do.

`cap_lp3_hier` is lp3 (`a∘r ⊑ t`, `t∘r ⊑ t2`, `∀t2.D`; the `late1` class) plus 130 transitive
subroles below t. They remain reachable and require the minimised retry.
HermiT finds Q, P and X unsatisfiable. Turning off state-cap recovery
restores the unencoded path and its counted miss.
"""
import pathlib
import warnings

import pytest

import rustdl

CAP_LP3_HIER = (
    pathlib.Path(__file__).resolve().parents[4]
    / "crates"
    / "owl-dl-cli"
    / "tests"
    / "fixtures"
    / "tableau_parent_eq"
    / "cap_lp3_hier.ofn"
)
Q = "http://ex/#Q"


@pytest.fixture(autouse=True)
def _no_contexts(monkeypatch):
    # On by default since the version after 0.9.0: the saturation then finds Q unsatisfiable by
    # itself, with and without the retry that these tests are about.
    monkeypatch.setenv("RUSTDL_SAT_INVERSE", "0")


def test_a_state_cap_fallback_is_retried_per_query(monkeypatch):
    monkeypatch.delenv("RUSTDL_NONSIMPLE_ENCODE", raising=False)
    monkeypatch.delenv("RUSTDL_NONSIMPLE_STATE_CAP_RETRY", raising=False)
    before = rustdl.unencoded_chain_block_sats()
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        assert rustdl.is_class_satisfiable(str(CAP_LP3_HIER), Q) is False
        assert rustdl.class_expression_satisfiable(str(CAP_LP3_HIER), "<http://ex/#Q>") is False
        assert rustdl.is_subclass_of(
            str(CAP_LP3_HIER), Q, "http://www.w3.org/2002/07/owl#Nothing"
        ) is True
    assert rustdl.unencoded_chain_block_sats() == before


def test_with_the_encoding_off_the_miss_is_counted(monkeypatch):
    # The control: the same query through main's unencoded path reads `sat`, counted.
    monkeypatch.setenv("RUSTDL_NONSIMPLE_ENCODE", "0")
    before = rustdl.unencoded_chain_block_sats()
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        assert rustdl.is_class_satisfiable(str(CAP_LP3_HIER), Q) is True
    assert rustdl.unencoded_chain_block_sats() > before


def _cap_lp3_hier_with(tmp_path, extra):
    # `cap_lp3_hier` plus `extra` before its closing parenthesis (CRLF-safe).
    src = CAP_LP3_HIER.read_text().replace("\r\n", "\n")
    out = src.replace("\n)\n", "\n" + extra + "\n)\n", 1)
    assert extra in out
    path = tmp_path / "cap_lp3_hier_abox.ofn"
    path.write_text(out)
    return str(path)


Z = "http://ex/#Z"
QI = "Declaration(NamedIndividual(:i)) ClassAssertion(:Q :i)"


def test_the_instance_functions_take_the_retry(monkeypatch, tmp_path):
    # #791: `Q(i)` with Q unsat (HermiT) makes the KB inconsistent; with the retry the three
    # instance functions find that, instead of answering "no" / nothing.
    monkeypatch.delenv("RUSTDL_NONSIMPLE_STATE_CAP_RETRY", raising=False)
    path = _cap_lp3_hier_with(tmp_path, QI)
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        with pytest.raises(rustdl.RustdlError, match="inconsistent"):
            rustdl.is_instance_of(path, Z, "http://ex/#i")
        with pytest.raises(rustdl.RustdlError, match="inconsistent"):
            rustdl.instances_of(path, Z)
        with pytest.raises(rustdl.RustdlError, match="inconsistent"):
            rustdl.class_expression_instances(path, "<http://ex/#Z>")


def test_the_instance_functions_answer_a_consistent_abox(monkeypatch, tmp_path):
    monkeypatch.delenv("RUSTDL_NONSIMPLE_STATE_CAP_RETRY", raising=False)
    path = _cap_lp3_hier_with(tmp_path, "Declaration(NamedIndividual(:k)) ClassAssertion(:Z :k)")
    before = rustdl.unencoded_chain_block_sats()
    assert rustdl.is_instance_of(path, Z, "http://ex/#k") is True
    assert rustdl.instances_of(path, Z) == ["http://ex/#k"]
    assert rustdl.class_expression_instances(path, "<http://ex/#Z>") == ["http://ex/#k"]
    assert rustdl.unencoded_chain_block_sats() == before


def test_the_retry_switch_restores_mains_answers(monkeypatch, tmp_path):
    # `RUSTDL_NONSIMPLE_STATE_CAP_RETRY=0`: main's miss again, counted by #712 and warned.
    monkeypatch.setenv("RUSTDL_NONSIMPLE_STATE_CAP_RETRY", "0")
    path = _cap_lp3_hier_with(tmp_path, QI)
    with pytest.warns(rustdl.CompletenessNotGuaranteedWarning):
        assert rustdl.is_instance_of(path, Z, "http://ex/#i") is False
    with pytest.warns(rustdl.CompletenessNotGuaranteedWarning):
        assert rustdl.instances_of(path, Z) == []
    with pytest.warns(rustdl.CompletenessNotGuaranteedWarning):
        assert rustdl.class_expression_instances(path, "<http://ex/#Z>") == []
