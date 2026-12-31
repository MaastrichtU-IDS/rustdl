# rustdl 0.9.0 against KM, Konclude and HermiT (2026-12-31)

All 1,920 ORE ontologies, `classify`, one core, 60 s elapsed time and 8 GB per file.
[`index.html`](index.html) is the full page with charts; open it in a browser.

| Reasoner | Answered | Out of time | Refused or unreadable |
|---|---|---|---|
| Konclude 0.7.0 | 1,857 | 41 | 22 |
| rustdl 0.9.0 | 1,779 (76 marked incomplete) | 132 | 9 |
| KM 2.1.4 | 1,672 (1,880 with `--lenient`) | 35 | 213 |
| HermiT 1.4.5.456 | 1,425 | 466 | 29 |

| Same files | rustdl | KM | Konclude | HermiT |
|---|---|---|---|---|
| CPU s, 1,389 files all four answer | 1,744 | 869 | 1,404 | 20,727 |
| CPU s, 1,561 files all but HermiT answer | 3,971 | 1,991 | 3,443 | – |
| Median memory on the 1,389 files, MB | 20 | 17 | 33 | 383 |

HermiT needs at least 7 CPU seconds per run, mostly to start Java, so its total says little about
small files.

**Where rustdl is behind:** it needs 2.0 times KM's CPU time and 1.2 times Konclude's on the files
all three answer, and at least one other reasoner answers 108 of the 132 files it does not finish.

**Agreement:** consistency, unsatisfiable classes and the closure over named classes differ on six
files. rustdl misses results in three of them, 1707, 4796 and 9540, and marks all three `incomplete`.
In 15682 Konclude misses 12 relations that the other three find. 6333 and 3794 (KM finds one and 11
relations more than Konclude) are not settled: rustdl and HermiT ran out of time.

**Corrected on the same day.** The first version of this report included spells in which the machine was
up to ten times slower, also in CPU time (01:08–01:33 and two shorter ones). It had 4 answered files
fewer for rustdl, 12 for KM, 13 for Konclude and 48 for HermiT, and it said that rustdl misses the
inconsistency of 8445. rustdl 0.9.0 finds it: the slow machine had cut its check.

## Reading the numbers

- Published binaries (sha256 in `PINS`). rustdl is the musl release asset with one thread. HermiT is
  the one inside ROBOT.
- Everything that ran in a slow spell was run again for all four reasoners, and the second run counts.
  Every other timeout was run again too, and the second run counts if it finished
  (`recheck_list.py`, `recheck.sh`, `overlay.py`).
- Times are CPU seconds, otherwise one run per file. The first 120 files ran one at a time, the rest six at a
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
