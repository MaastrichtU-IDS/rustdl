"""#775: under an address-space limit (`ulimit -v` / RLIMIT_AS) the reasoner's worker
pool, one 32 MiB-stack thread per CPU, does not fit. rustdl used to set it up as
rayon's one-shot global pool and ignore the failure, so classify raised
`PanicException` ("The global thread pool has not been initialized") on that call and
on every later call in the interpreter. Now the pool is retried with fewer threads.

The limit is process-wide, so the classifying runs in a child interpreter."""

import os
import subprocess
import sys
import textwrap

import pytest

ONTOLOGY = """Prefix(:=<http://example.org/775#>)
Ontology(<http://example.org/775/pool-crash>
Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:D))
SubClassOf(:A ObjectUnionOf(:B :C))
SubClassOf(:B :D)
SubClassOf(:C :D)
)
"""

CHILD = textwrap.dedent(
    """
    import resource, sys
    limit = int(sys.argv[2])
    resource.setrlimit(resource.RLIMIT_AS, (limit, limit))
    import rustdl
    data = open(sys.argv[1], "rb").read()
    for _ in range(2):
        r = rustdl.classify_bytes(data, format="ofn", per_pair_timeout_ms=10000)
        assert r.is_subclass("http://example.org/775#A", "http://example.org/775#D")
    print("775-CHILD-OK")
    """
)


@pytest.mark.skipif(not sys.platform.startswith("linux"), reason="RLIMIT_AS is Linux-only here")
def test_classify_twice_when_the_pool_does_not_fit(tmp_path):
    path = tmp_path / "pool-crash.ofn"
    path.write_text(ONTOLOGY)
    # Room for the interpreter, the module and a few workers, not for 64 workers at
    # 32 MiB of stack each (2 GiB).
    limit = 1024 * 1024 * 1024
    env = {k: v for k, v in os.environ.items() if k != "RUSTDL_RAYON_STACK_MB"}
    env["RAYON_NUM_THREADS"] = "64"
    out = subprocess.run(
        [sys.executable, "-c", CHILD, str(path), str(limit)],
        capture_output=True,
        text=True,
        env=env,
        timeout=120,
    )
    assert out.returncode == 0 and "775-CHILD-OK" in out.stdout, out.stderr
    assert "could not start the default worker pool" in out.stderr, (
        "the limit must actually force a retry, or this test proves nothing: " + out.stderr
    )
