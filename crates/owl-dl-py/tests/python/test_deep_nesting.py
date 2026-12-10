"""#699: a deeply nested class expression is answered up to the nesting limit (30,000 by
default, ``RUSTDL_MAX_NESTING``) and refused with ``ParseError`` beyond it, instead of
aborting the interpreter on a stack overflow. Parsing runs on a stack sized from the input,
so the caller's thread stack does not matter.

Each fixture is ``A ⊑ ∃r.∃r.…∃r.B`` with ``B ⊑ ⊥`` in OWL/XML, so ``A`` is unsatisfiable
whenever the file is read.
"""

import threading

import pytest
import rustdl

X = "http://ex/#"
LIMIT = 30000
# The lowered limit the justification tests run under (a 30,000-deep search is slow).
LOW = 2000


def owx(depth):
    some = f'<ObjectSomeValuesFrom><ObjectProperty IRI="{X}r"/>'
    ce = some * depth + f'<Class IRI="{X}B"/>' + "</ObjectSomeValuesFrom>" * depth
    return f"""<?xml version="1.0"?>
<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="http://ex/o">
<Declaration><Class IRI="{X}A"/></Declaration>
<Declaration><Class IRI="{X}B"/></Declaration>
<Declaration><ObjectProperty IRI="{X}r"/></Declaration>
<SubClassOf><Class IRI="{X}A"/>{ce}</SubClassOf>
<SubClassOf><Class IRI="{X}B"/><Class IRI="http://www.w3.org/2002/07/owl#Nothing"/></SubClassOf>
</Ontology>
"""


def on_small_stack(f):
    """Run ``f`` on a thread with a 1 MiB stack (a Windows main thread's size)."""
    previous = threading.stack_size(1 << 20)
    try:
        box = {}

        def run():
            try:
                box["value"] = f()
            except BaseException as e:  # re-raised on the calling thread
                box["error"] = e

        t = threading.Thread(target=run)
        t.start()
        t.join()
    finally:
        threading.stack_size(previous)
    if "error" in box:
        raise box["error"]
    return box["value"]


def test_at_the_limit_the_file_is_answered_on_a_small_stack(tmp_path):
    path = tmp_path / "at.owx"
    path.write_text(owx(LIMIT))
    sat = on_small_stack(lambda: rustdl.is_class_satisfiable(str(path), f"{X}A"))
    assert sat is False
    result = on_small_stack(lambda: rustdl.classify(str(path)))
    assert f"{X}A" in result.unsatisfiable


def test_at_a_lowered_limit_justify_and_repair_answer_on_a_small_stack(tmp_path, monkeypatch):
    """#707's review: a justification or repair holds the deep axiom itself; it is copied,
    rendered and dropped on a stack sized for it, and the parsed ontology is dropped on one
    too, not on the caller's 1 MiB thread. Under a lowered limit, at that limit."""
    monkeypatch.setenv("RUSTDL_MAX_NESTING", str(LOW))
    path = tmp_path / "at.owx"
    path.write_text(owx(LOW))
    query = ["subclass", f"{X}A", f"{X}B"]
    js = on_small_stack(lambda: rustdl.justify(str(path), query))
    assert len(js) == 2
    repairs = on_small_stack(lambda: rustdl.repair(str(path), query))
    assert len(repairs) == 2

    def prepared():
        p = rustdl.prepare(str(path))
        got = p.justify(query)
        del p
        return got

    assert len(on_small_stack(prepared)) == 2


@pytest.mark.parametrize("depth", [LIMIT + 1, 50_000])
def test_past_the_limit_is_a_parse_error(tmp_path, depth):
    path = tmp_path / f"over-{depth}.owx"
    path.write_text(owx(depth))
    want = f"nested {depth} levels deep, more than the limit of {LIMIT}"
    with pytest.raises(rustdl.ParseError, match=want):
        on_small_stack(lambda: rustdl.classify(str(path)))
    with pytest.raises(rustdl.ParseError, match=want):
        on_small_stack(lambda: rustdl.classify_bytes(path.read_bytes(), format="owx"))


def test_rustdl_max_nesting_sets_the_limit(tmp_path, monkeypatch):
    path = tmp_path / "env.owx"
    path.write_text(owx(101))
    monkeypatch.setenv("RUSTDL_MAX_NESTING", "100")
    with pytest.raises(rustdl.ParseError, match="nested 101 levels deep, more than the limit of 100"):
        rustdl.classify(str(path))
    monkeypatch.setenv("RUSTDL_MAX_NESTING", "101")
    assert f"{X}A" in rustdl.classify(str(path)).unsatisfiable
