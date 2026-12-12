"""#712: with role chains the #671 encoding does not cover, a main-tableau model that rests
on any pair block is counted in `unencoded_chain_block_sats()` (process-wide), and
`is_consistent` warns that it relies on trusted consistency.

`uc1a` is satisfiable (an infinite hp-chain of A and B nodes is a model). The strict run
(main's rule) gives up on it after `RUSTDL_UNENCODED_CHAIN_STRICT_MS`, and the rerun's
one-sided chain-`sup` comparison blocks.
"""
import warnings

import rustdl

UC1A = """Prefix(:=<http://t/>)
Ontology(<http://t/uc1a_py>
InverseObjectProperties(:hp :po)
SubObjectPropertyOf(ObjectPropertyChain(:po :hp) :ov)
SubObjectPropertyOf(ObjectPropertyChain(:hp :ov) :ov)
SymmetricObjectProperty(:ov)
SubClassOf(:A ObjectSomeValuesFrom(:hp :A))
SubClassOf(:A ObjectUnionOf(:B :C))
ClassAssertion(:A :a)
)
"""


def test_a_consistent_on_an_unencoded_chain_block_is_flagged(tmp_path, monkeypatch):
    monkeypatch.setenv("RUSTDL_NONSIMPLE_ENCODE", "0")
    monkeypatch.setenv("RUSTDL_WEDGE_CONSISTENCY", "0")
    p = tmp_path / "uc1a.ofn"
    p.write_text(UC1A)
    before = rustdl.unencoded_chain_block_sats()
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        assert rustdl.is_consistent(str(p)) is True
    assert rustdl.unencoded_chain_block_sats() > before
    assert any(issubclass(w.category, rustdl.TrustedConsistencyWarning) for w in caught)
