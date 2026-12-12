"""The coded DKey-disjointness bit classes (`urn:rustdl-dkey:code:...`) are internal:
with the coded path forced on, no Python surface may return any `urn:rustdl-dkey` IRI.
The verdicts are the Konclude-and-HermiT answers the Rust canaries pin."""

import pathlib
import warnings

import rustdl

FIX = (
    pathlib.Path(__file__).resolve().parents[3]
    / "owl-dl-reasoner"
    / "tests"
    / "fixtures"
    / "dkey_coding"
)
C = "http://e#C"
D = "http://e#D"


def _clean(value):
    assert "urn:rustdl-dkey" not in repr(value), value


def test_no_python_surface_returns_a_bit_class(monkeypatch):
    monkeypatch.setenv("RUSTDL_DKEY_DISJOINT_CODE_MIN", "0")
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        for name in ("unsat_tbox_two_values", "neg_max_cardinality_two", "neg_functional_wide"):
            path = str(FIX / f"{name}.ofn")
            assert rustdl.is_consistent(path)
            c = rustdl.classify(path)
            _clean(c.classes())
            _clean(c.unsatisfiable())
            for cls in c.classes():
                _clean(c.equivalent_classes(cls))
                _clean(c.direct_subsumers(cls))
            _clean(rustdl.realize(path))
            _clean(rustdl.disjoint_classes(path))
            _clean(rustdl.materialize_inferred_subclass_axioms(path))
            _clean(rustdl.materialize_inferred_class_assertions(path))
        unsat = rustdl.classify(str(FIX / "unsat_tbox_two_values.ofn")).unsatisfiable()
        assert C in unsat and D not in unsat
        assert not rustdl.is_consistent(str(FIX / "pos_functional_two_values.ofn"))
