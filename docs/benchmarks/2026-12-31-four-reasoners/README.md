# rustdl 0.9.0 against KM, Konclude and HermiT (2026-12-31)

All 1,920 ORE ontologies, `classify`, one core, 60 s elapsed time and 8 GB per file.
[`index.html`](index.html) is the full page with charts; open it in a browser.

| Reasoner | Answered | Out of time | Refused or unreadable |
|---|---|---|---|
| Konclude 0.7.0 | 1,844 | 54 | 22 |
| rustdl 0.9.0 | 1,775 (83 marked incomplete) | 136 | 9 |
| KM 2.1.4 | 1,660 (1,868 with `--lenient`) | 47 | 213 |
| HermiT 1.4.5.456 | 1,377 | 514 | 29 |

| Same files | rustdl | KM | Konclude | HermiT |
|---|---|---|---|---|
| CPU s, 1,341 files all four answer | 1,586 | 833 | 1,333 | 19,428 |
| CPU s, 1,545 files all but HermiT answer | 3,919 | 1,996 | 3,332 | – |
| Median memory on the 1,341 files, MB | 19 | 17 | 32 | 382 |

HermiT needs at least 7 CPU seconds per run, mostly to start Java, so its total says little about
small files.

**Where rustdl is behind:** it needs 2.0 times KM's CPU time and 1.2 times Konclude's on the files
all three answer, and at least one other reasoner answers 112 of the 136 files it does not finish.

**Agreement:** consistency, unsatisfiable classes and the closure over named classes differ on six
files. rustdl misses results in four of them: 1707, 4796 and 9540 (marked `incomplete`) and 8445, an
inconsistent ontology it calls consistent (`consistency_undetermined: true`, but `incomplete: false`).
In 15682 Konclude misses 12 relations that the other three find. 6333 (KM one relation more than
Konclude) is not settled.

## Reading the numbers

- Published binaries (sha256 in `PINS`). rustdl is the musl release asset with one thread. HermiT is
  the one inside ROBOT.
- Times are CPU seconds, one run per file. The first 120 files ran one at a time, the rest six at a
  time on separate cores; repeating 60 files showed median CPU differences of 0–5% (`interf.py`).
- Konclude exits 0 with an empty hierarchy when it cannot read a file. Those 18 files count as
  unreadable; 4 more crashed.
- HermiT's `InconsistentOntologyException` counts as the answer "inconsistent" (42 files).
- KM refuses input that is not OWL 2 DL. `--lenient` skips those parts; it ran on the 212 refused
  files after the main run and answered 208.
- The rustdl developers ran this, on a collection rustdl has been tuned on.

## Files

- `per-file.tsv`: status, CPU, elapsed time and peak memory per file and reasoner. `summary.json`: the
  aggregates and every difference.
- `scripts/`: `drive4c.sh` (runs `wrap4.sh` through owl-reasoner-harness), `run4.py` (limits and
  measurement), `eval4.py` (statuses and answer comparison, with `normalise.py`), `analyse.py`,
  `build_page.py`. The paths in them are those of our machine.
