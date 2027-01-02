# rustdl 0.10.0 against KM, Konclude and HermiT (2027-01-02)

All 1,920 ORE ontologies, `classify`, one core, 60 s elapsed time and 8 GB per file.
[`index.html`](index.html) is the full page with charts; open it in a browser. The comparison of
rustdl 0.9.0 and KM 2.1.4 is in [`../2026-12-31-four-reasoners`](../2026-12-31-four-reasoners).

| Reasoner | Answered | Out of time | Refused or unreadable |
|---|---|---|---|
| Konclude 0.7.0 | 1,857 | 41 | 22 |
| rustdl 0.10.0 | 1,844 (71 marked incomplete) | 67 | 9 |
| KM 2.1.7 | 1,674 (1,883 with `--lenient`) | 33 | 213 |
| HermiT 1.4.5.456 | 1,425 | 466 | 29 |

| Same files | rustdl | KM | Konclude | HermiT |
|---|---|---|---|---|
| CPU s, 1,398 files all four answer | 1,378 | 903 | 1,427 | 21,063 |
| CPU s, 1,612 files all but HermiT answer | 3,756 | 2,518 | 3,951 | – |
| Median memory on the 1,398 files, MB | 20 | 17 | 33 | 384 |

HermiT needs at least 7 CPU seconds per run, mostly to start Java, so its total says little about
small files.

**Since 0.9.0:** rustdl answers 1,844 files instead of 1,779. It needs 1.5 times KM's CPU time instead
of 2.0, and 0.95 times Konclude's instead of 1.2, each on the files all three answered at the time.

**Where rustdl is behind:** of the files that take either one a CPU second or more, rustdl is more than
twice as slow as Konclude on 208 and more than twice as fast on 73. At least one other reasoner answers
52 of the 67 files that rustdl does not finish.

**Agreement:** consistency, unsatisfiable classes and the closure over named classes differ on eight
files. rustdl misses results in five of them, 1508, 1707, 4796, 6134 and 9540, and marks all five
`incomplete`. It did not finish 1508 and 6134 before. In 15682 Konclude misses 12 relations that the
other three find. 6333 and 3794 (KM finds one and 11 relations more than Konclude) are not settled:
rustdl and HermiT ran out of time.

## Reading the numbers

- Published binaries (sha256 in `PINS`). rustdl is the musl release asset with one thread. HermiT is
  the one inside ROBOT.
- rustdl and KM ran on all files on 2027-01-02. **The Konclude and HermiT results are those of
  2026-12-30/31**, because their versions have not changed. Both ran again on 110 files: median CPU
  ratio 1.004 and 1.011, totals 7% and 1% higher.
- Six files ran at a time on separate cores. Every timeout of rustdl and KM was run again, and the second
  run counts if it finished (six files for KM, none for rustdl). Apart from that it is one run per file.
- Konclude exits 0 with an empty hierarchy when it cannot read a file. Those 18 files count as
  unreadable; 4 more crashed.
- HermiT's `InconsistentOntologyException` counts as the answer "inconsistent".
- KM refuses input that is not OWL 2 DL (212 files), and one file that its default route does not cover.
  `--lenient` ran on those 213 after the main run and answered 209.
- The rustdl developers ran this, on a collection rustdl has been tuned on.

## Files

- `per-file.tsv`: status, CPU, elapsed time and peak memory per file and reasoner. `summary.json`: the
  aggregates and every difference.
- `scripts/`: what changed for this run. `drive5.sh` runs `wrap5.sh`, `recheck5.sh` repeats the timeouts, and
  `after5.sh` does the rest. `run4.py`, `eval4.py` and `normalise.py` are those of the earlier comparison.
  The paths in them are those of our machine.
