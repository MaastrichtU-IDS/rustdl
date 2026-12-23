"""#712: with role chains the #671 encoding does not cover, a main-tableau model that rests
on any pair block is counted in `unencoded_chain_block_sats()` (process-wide), and
`is_consistent` warns that it relies on trusted consistency.

`uc1a` is satisfiable (an infinite hp-chain of A and B nodes is a model). The strict run
(main's rule) gives up on it after `RUSTDL_UNENCODED_CHAIN_STRICT_MS`, and the rerun's
one-sided chain-`sup` comparison blocks.
"""
import pathlib
import warnings

import pytest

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


# #674: the state-cap fallback checks the prefix. With the disjointness
# removed a satisfiable recursive model still carries the #712 warning.

SC_LP3 = (
    pathlib.Path(__file__).resolve().parents[3]
    / "owl-dl-cli" / "tests" / "fixtures" / "tableau_parent_eq" / "sc_lp3.ofn"
)
LP3 = """Prefix(:=<http://ex/#>)
Ontology(<http://ex/lp3>
SubObjectPropertyOf(ObjectPropertyChain(:a :r) :t)
SubObjectPropertyOf(ObjectPropertyChain(:t :r) :t2)
SubClassOf(:Q ObjectSomeValuesFrom(:b :P))
SubClassOf(:P ObjectSomeValuesFrom(:r :X))
SubClassOf(:X ObjectSomeValuesFrom(:r :Z))
SubClassOf(:X ObjectSomeValuesFrom(:a :P))
SubClassOf(:X ObjectAllValuesFrom(:t2 :D))
DisjointClasses(:Z :D)
Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:X)) Declaration(Class(:Z))
Declaration(Class(:D)) Declaration(ObjectProperty(:a)) Declaration(ObjectProperty(:b))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:t2))
)
"""
P = "http://ex/#P"
NOTHING = "http://www.w3.org/2002/07/owl#Nothing"


def _chain_block_warnings(caught):
    return [
        w for w in caught
        if issubclass(w.category, rustdl.CompletenessNotGuaranteedWarning)
        and "#712" in str(w.message)
    ]


def test_a_per_query_sat_on_an_unencoded_chain_block_warns(tmp_path):
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        assert rustdl.is_class_satisfiable(str(SC_LP3), P) is False
        assert rustdl.is_subclass_of(str(SC_LP3), P, NOTHING) is True
        assert rustdl.class_expression_satisfiable(str(SC_LP3), f"<{P}>") is False
    assert not _chain_block_warnings(caught)
    control = tmp_path / "sc_control.ofn"
    control.write_text(SC_LP3.read_text().replace("DisjointClasses(:Z :D)", ""))
    path = str(control)
    for call, expected in (
        (lambda: rustdl.is_class_satisfiable(path, P), True),
        (lambda: rustdl.is_subclass_of(path, P, NOTHING), False),
        (lambda: rustdl.class_expression_satisfiable(path, f"<{P}>"), True),
    ):
        with warnings.catch_warnings(record=True) as caught:
            warnings.simplefilter("always")
            assert call() is expected
        assert _chain_block_warnings(caught), [str(w.message) for w in caught]


def test_an_encoded_context_does_not_warn(tmp_path):
    p = tmp_path / "lp3.ofn"
    p.write_text(LP3)
    with warnings.catch_warnings(record=True) as caught:
        warnings.simplefilter("always")
        assert rustdl.is_class_satisfiable(str(p), P) is False
    assert not _chain_block_warnings(caught), [str(w.message) for w in caught]


# #674: every per-query native is rebound through the #712 watcher. Listed here, not read from
# the module, so a native dropped from the rebinding block fails this test.
WATCHED = [
    "is_consistent", "is_class_satisfiable", "is_subclass_of", "is_instance_of",
    "instances_of", "realize", "disjoint_classes", "disjoint_object_properties",
    "disjoint_data_properties", "object_property_hierarchy", "data_property_hierarchy",
    "same_individuals", "different_individuals", "object_property_values",
    "data_property_values", "class_expression_satisfiable",
    "class_expression_entailed_subclass", "class_expression_instances",
    "materialize_inferred_class_assertions", "materialize_inferred_property_assertions",
    "materialize_inferred_data_property_assertions", "materialize_existential_successors",
    "materialize_inferred_subobjectproperty_axioms",
    "materialize_inferred_subdataproperty_axioms",
]
# Not per-query: whole-ontology passes with their own completeness signals (`classify`'s
# `completeness_guaranteed`, `diagnose`'s #752 warning) or no reasoning verdict.
EXEMPT = {
    "classify", "classify_bytes", "conversion_notes", "materialize_inferred_subclass_axioms",
    "justify", "justify_all", "diagnose", "repair",
}


def test_every_native_is_watched_or_exempt():
    natives = {
        k[1:-len("_native")]
        for k in vars(rustdl)
        # `_native` itself is the extension module, not a query.
        if k.startswith("_") and k.endswith("_native") and k != "_native"
        and not k.startswith("__")
    }
    assert natives == set(WATCHED) | EXEMPT, (
        sorted(natives - set(WATCHED) - EXEMPT),
        sorted((set(WATCHED) | EXEMPT) - natives),
    )
    assert not set(WATCHED) & EXEMPT


@pytest.mark.parametrize("name", WATCHED)
def test_every_per_query_native_is_watched(name):
    native = getattr(rustdl, f"_{name}_native")
    assert getattr(native, "_rustdl_watches_chain_blocks", False), name


@pytest.mark.parametrize("name", sorted(EXEMPT))
def test_exempt_natives_are_not_watched(name):
    native = getattr(rustdl, f"_{name}_native")
    assert not getattr(native, "_rustdl_watches_chain_blocks", False), name
