"""#692: a restriction on a non-simple property outside OWL 2 DL (here `Functional` on a
transitive property) is reasoned with, but the saturator does not merge on it, so a
negative answer may be wrong. Python says so: `NonSimpleOutOfProfileWarning` and
`Classification.nonsimple_out_of_profile`, which voids `completeness_guaranteed`. The
positive fixture's merge entails `S ⊑ T`, which classify must still report (the fragment
gate sends it past the saturator). The control has no transitive property."""
import warnings

import rustdl

E = "http://e#"
HEAD = """Prefix(:=<http://e#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(
Declaration(Class(:S)) Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:T))
Declaration(ObjectProperty(:s))
FunctionalObjectProperty(:s)
SubClassOf(:S ObjectSomeValuesFrom(:s :A))
SubClassOf(:S ObjectSomeValuesFrom(:s :B))
SubClassOf(ObjectSomeValuesFrom(:s ObjectIntersectionOf(:A :B)) :T)
"""
POSITIVE = HEAD + "TransitiveObjectProperty(:s)\n)"
CONTROL = HEAD + ")"


def _write(tmp_path, name, src):
    p = tmp_path / name
    p.write_text(src)
    return str(p)


def _ns_warnings(fn, *args, **kwargs):
    with warnings.catch_warnings(record=True) as rec:
        warnings.simplefilter("always")
        result = fn(*args, **kwargs)
    return result, [
        w for w in rec if issubclass(w.category, rustdl.NonSimpleOutOfProfileWarning)
    ]


def test_an_out_of_profile_axiom_warns_and_voids_the_guarantee(tmp_path):
    path = _write(tmp_path, "pos.ofn", POSITIVE)
    c, ws = _ns_warnings(rustdl.classify, path)
    assert len(ws) == 1, [str(w.message) for w in ws]
    assert str(ws[0].message).startswith("classify: 1 axiom(s)")
    assert ws[0].filename == __file__, ws[0].filename
    assert c.nonsimple_out_of_profile == 1
    assert c.completeness_guaranteed is False
    # The merge's consequence survives on classify (the gate keeps it off the
    # saturator-only route).
    assert c.is_subclass(E + "S", E + "T")
    c, ws = _ns_warnings(rustdl.classify_bytes, POSITIVE.encode(), format="ofn")
    assert ws, "classify_bytes"
    assert c.nonsimple_out_of_profile == 1
    for fn, args in (
        (rustdl.is_consistent, ()),
        (rustdl.is_subclass_of, (E + "S", E + "T")),
        (rustdl.is_class_satisfiable, (E + "S",)),
    ):
        _, ws = _ns_warnings(fn, path, *args)
        assert len(ws) == 1, (fn.__name__, [str(w.message) for w in ws])
        assert str(ws[0].message).startswith(fn.__name__ + ":")


def test_the_control_is_silent_and_guaranteed(tmp_path):
    path = _write(tmp_path, "ctl.ofn", CONTROL)
    c, ws = _ns_warnings(rustdl.classify, path)
    assert not ws, [str(w.message) for w in ws]
    assert c.nonsimple_out_of_profile == 0
    assert c.is_subclass(E + "S", E + "T")
    _, ws = _ns_warnings(rustdl.is_consistent, path)
    assert not ws


def test_conversion_notes_carry_the_count(tmp_path):
    """The wrappers' fallback (`_conversion_notes`) carries the count too."""
    assert rustdl._conversion_notes(_write(tmp_path, "pos.ofn", POSITIVE))[4] == 1
    assert rustdl._conversion_notes(_write(tmp_path, "ctl.ofn", CONTROL))[4] == 0
