"""#674: where the #671 encoding falls back on its state cap, the per-query functions retry
it with minimised automata, as the CLI's `sat`/`subclass`/`sat-expr`/... do.

`cap_lp3` is lp3 (`a∘r ⊑ t`, `t∘r ⊑ t2`, `∀t2.D`; the `late1` class) plus 2,100 unused
transitive roles, which push the plain analysis over the total state cap. HermiT: `Q`, `P`
and `X` are unsat. Unencoded (main's fallback, and still `classify`'s), `Q` reads `sat` on a
pair block that #712 counts in `unencoded_chain_block_sats()`. With the retry, the encoding
applies and `Q` is unsat, uncounted.
"""
import pathlib
import warnings

import rustdl

CAP_LP3 = (
    pathlib.Path(__file__).resolve().parents[4]
    / "crates"
    / "owl-dl-cli"
    / "tests"
    / "fixtures"
    / "tableau_parent_eq"
    / "cap_lp3.ofn"
)
Q = "http://ex/#Q"


def test_a_state_cap_fallback_is_retried_per_query(monkeypatch):
    monkeypatch.delenv("RUSTDL_NONSIMPLE_ENCODE", raising=False)
    before = rustdl.unencoded_chain_block_sats()
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        assert rustdl.is_class_satisfiable(str(CAP_LP3), Q) is False
        assert rustdl.class_expression_satisfiable(str(CAP_LP3), "<http://ex/#Q>") is False
        assert rustdl.is_subclass_of(
            str(CAP_LP3), Q, "http://www.w3.org/2002/07/owl#Nothing"
        ) is True
    assert rustdl.unencoded_chain_block_sats() == before


def test_with_the_encoding_off_the_miss_is_counted(monkeypatch):
    # The control: the same query through main's unencoded path reads `sat`, counted.
    monkeypatch.setenv("RUSTDL_NONSIMPLE_ENCODE", "0")
    before = rustdl.unencoded_chain_block_sats()
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        assert rustdl.is_class_satisfiable(str(CAP_LP3), Q) is True
    assert rustdl.unencoded_chain_block_sats() > before
