"""#752: `diagnose` and `debug` emit `CompletenessNotGuaranteedWarning` when the ontology is
consistent and the list of unsatisfiable classes is not guaranteed complete, and not on a
pure-EL ontology whose classification is guaranteed complete."""

import warnings

import rustdl

# `par1t` (crates/owl-dl-cli/tests/fixtures/nonsimple_tableau): HermiT says `Q` is unsat;
# rustdl finds it with the parent-label guard (#754), but the list still rests on trusted
# `Sat`s, so the warning stays.
PAR1T = """Prefix(:=<http://ex/#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://ex/cx>
Declaration(Class(:Q)) Declaration(Class(:P)) Declaration(Class(:A)) Declaration(Class(:K))
Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S))
InverseFunctionalObjectProperty(:R)
SubClassOf(:Q :P) SubClassOf(:Q :K) SubClassOf(:Q ObjectSomeValuesFrom(:S :P))
SubClassOf(:P ObjectSomeValuesFrom(:R :A))
SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:R) :K))
SubClassOf(:K ObjectAllValuesFrom(ObjectInverseOf(:S) owl:Nothing))
Declaration(ObjectProperty(:tt)) TransitiveObjectProperty(:tt)
)
"""

# Pure EL: `X` unsat, classification guaranteed complete.
EL = """Prefix(:=<http://ex.org/>)
Ontology(<http://ex.org/uc>
Declaration(Class(:Y)) Declaration(Class(:F)) Declaration(Class(:X))
Declaration(ObjectProperty(:r))
ObjectPropertyRange(:r :F)
DisjointClasses(:Y :F)
SubClassOf(:X ObjectSomeValuesFrom(:r :Y))
)
"""


def _caught(fn):
    with warnings.catch_warnings(record=True) as w:
        warnings.simplefilter("always")
        value = fn()
    return value, [x for x in w if issubclass(x.category, rustdl.CompletenessNotGuaranteedWarning)]


def test_diagnose_warns_when_the_unsat_list_is_not_guaranteed(tmp_path):
    p = tmp_path / "par1t.ofn"
    p.write_text(PAR1T)
    (consistent, roots, derived), found = _caught(lambda: rustdl.diagnose(str(p)))
    assert consistent is True
    # HermiT's answer, found since the parent-label guard is on by default (#754).
    assert roots == ["http://ex/#Q"] and derived == []
    assert len(found) == 1, [str(w.message) for w in found]
    assert "not guaranteed complete" in str(found[0].message)
    d, found = _caught(lambda: rustdl.debug(str(p)))
    assert d.consistent is True
    assert len(found) == 1, [str(w.message) for w in found]


def test_no_warning_on_a_guaranteed_complete_control(tmp_path):
    p = tmp_path / "el.ofn"
    p.write_text(EL)
    assert rustdl.classify(str(p)).completeness_guaranteed is True
    (consistent, roots, _), found = _caught(lambda: rustdl.diagnose(str(p)))
    assert consistent is True
    assert roots == ["http://ex.org/X"]
    assert found == []
    _, found = _caught(lambda: rustdl.debug(str(p)))
    assert found == []
