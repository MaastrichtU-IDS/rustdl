# RustDL Mac handoff

Preservation only. These are historical workbench files with different
base revisions, paths, build profiles and time budgets. Do not execute
the whole collection. Review scripts before use. Some expect a disposable
checkout, edit inputs, or launch substantial benchmark batches.

Each JSONL record contains the original UTF-8 text, its SHA-256 and one
or more relative paths. Repeated copies share a record. From this folder,
restore into a **new** scratch directory with Python 3. No command below
runs RustDL or installs dependencies.

```sh
python3 - <<'PY'
import hashlib, json
from pathlib import Path
out = Path("restored")
out.mkdir()
for part in sorted(Path(".").glob("*-*.jsonl")):
    for line in part.read_text(encoding="utf-8").split("\n"):
        if not line:
            continue
        record = json.loads(line)
        data = record["text"].encode("utf-8")
        assert hashlib.sha256(data).hexdigest() == record["sha256"]
        for name in record["paths"]:
            p = out / name
            assert out.resolve() in p.resolve().parents
            p.parent.mkdir(parents=True, exist_ok=True)
            with p.open("xb") as f:
                f.write(data)
PY
```

| Parts or restored path | What to use it for |
| --- | --- |
| scripts-* | Python, shell and Java programs. Start with the directories below. Invoke through the interpreter, as executable bits are not preserved. |
| fixtures-* | Small synthetic OFN, OWL/XML and RDF/XML examples, controls and reduced cases. The original ORE corpus is separate. |
| results-* | Historical CSV and TSV tables, timings, group coverage and evidence summaries. Use the dated paired ledger for the latest controlled comparison. |
| review-* | Review notes, expected answers, scripts and comparison summaries. |
| final2133/run.py, analyze.py, table.py | Paired execution, hash checks, closure comparison and timing table. Adapt binary and corpus paths before use. |
| final2133/eligible, stress-ids, audit.py, verifyfinal, verifytrust.py | Pool membership, fixed-pair coverage, required evidence and trust comparison. Several shell fragments assume previous output folders. |
| final2133/stress_frontier.py, over.py, replays.py | Repeated 8- and 16-process frontier checks and timing aggregation. |
| modules/ | Java OWLAPI module extraction, HermiT probes and minimization, with Python drivers. Compile the selected Java helpers against the appropriate ROBOT jar. |
| adaptive/Audit.java and leanwalk/AuditLinks.java | Independent satisfiability checks for exclusions and complementary tests for positive links. Read each driver's polarity before interpreting a boolean. |
| probes/gen.py, semcases/make.py, ex834/generate.py | Synthetic probe, semantic variant and chain-prefix case generators. |
| review-815/tool, review-836-839, review/block-guards | Parent blocking generators, mutations, expected results and reduced failures. |
| review/po-check and review/verify839 | Repetition, timing and answer comparisons for the parent-refusal work. |
| cert-audit/ | Parser round-trip and semantic differential generators, including base, prefix, header and Unicode cases. |
| anchorbench/ and chain4/ | Non-Horn anchor ablations and chain-related profiling scripts, patches and measurements. |
| bench777km/ and root scripts containing 777 | Historical incremental GO and ORE comparison helpers. |
| cases674, cases724, cases765new, recheck-754-765 | Reduced cases and controls for earlier inference defects. |
| Other experiment directories | Intermediate timing or search-policy variants. Duplicate paths represent shared source text, not independent evidence. |

The archive is selective. It excludes credentials, full benchmark ontologies,
environment caches, compiled dependencies, raw build directories and most
raw traces. The separate large-file ledger records excluded large inputs,
archives, standalone outputs and binaries, with sizes in bytes. Its purpose
labels are inferred from the file type. Rebuild binaries on the server.

The extras-* parts preserve six loose source comparisons against 62fb4d0,
the anchor diagnostic and tests, and cert-audit/tdiff cases and tables
for historical ABox and chain discrepancies. These are leads for reproduction.
The [exclusion ledger](large-files.csv) gives relative names, byte counts
and likely uses for large files outside ordinary build and dependency caches.
