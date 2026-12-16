"""#722 stage 3b: `string_check_incomplete`, the string-language checks the
`RUSTDL_STRING_CHECK_WORK` budget cut.

`x : ≥677 p.[a-z]{2}` puts 677 values in a 676-word language (inconsistent, HermiT).
At one work unit the count is cut: every surface misses the clash and says so, through
`Classification.string_check_incomplete` and `IncompleteQueryWarning`.
"""
import warnings

import pytest

import rustdl

ONTO = """Prefix(:=<http://e/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://e/sci_py>
Declaration(DataProperty(:p)) Declaration(NamedIndividual(:x))
ClassAssertion(DataMinCardinality(677 :p DatatypeRestriction(xsd:string xsd:pattern "[a-z]{2}")) :x)
)
"""


@pytest.fixture
def onto(tmp_path):
    p = tmp_path / "sci.ofn"
    p.write_text(ONTO)
    return str(p)


def test_default_budget_decides_it_unsignalled(onto, monkeypatch):
    monkeypatch.delenv("RUSTDL_STRING_CHECK_WORK", raising=False)
    with warnings.catch_warnings():
        warnings.simplefilter("error", rustdl.IncompleteQueryWarning)
        assert rustdl.is_consistent(onto) is False
    c = rustdl.classify(onto)
    assert c.string_check_incomplete == 0


def test_a_cut_is_signalled(onto, monkeypatch):
    monkeypatch.setenv("RUSTDL_STRING_CHECK_WORK", "1")
    c = rustdl.classify(onto)
    assert isinstance(c.string_check_incomplete, int)
    assert c.string_check_incomplete > 0
    assert c.completeness_guaranteed is False
    with pytest.warns(rustdl.IncompleteQueryWarning, match="RUSTDL_STRING_CHECK_WORK"):
        assert rustdl.is_consistent(onto) is True
    with pytest.warns(rustdl.IncompleteQueryWarning, match="RUSTDL_STRING_CHECK_WORK"):
        rustdl.realize(onto)
    with pytest.warns(rustdl.IncompleteQueryWarning, match="RUSTDL_STRING_CHECK_WORK"):
        rustdl.object_property_hierarchy(onto)
