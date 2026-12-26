# ORE 11196 and 11553 module audit

The 100 s runs at 6a646dec (local and positive switches enabled) logged
5,632 distinct unresolved ordered pairs. **All 5,632 were refuted.**
The audit found no missing positive subsumption in this sample. It
does not cover pairs the walk never reached.

| ORE | Sources | Pairs | HermiT on original | HermiT on intact STAR | Checked model on original |
|---|---:|---:|---:|---:|---:|
| 11196 | 63 | 2,768 | 373 | 1,013 | 1,382 |
| 11553 | 149 | 2,864 | 1,905 | 798 | 161 |

The last three columns partition the pairs. For each source A the
signature includes A and all its traced candidate supers B. OWLAPI
STAR locality extraction preserves entailments over this signature.
A satisfiable A intersected with the complements of the candidates
refutes every pair in the group. A failed joint test alone would say
nothing about an individual pair. Only completed positive satisfiability
answers count. The 17 remaining rows used finite models validated
against every axiom of the original source with the verification index
disabled. Bounded failure supplies no conclusion.

## Independent classification

Full-input HermiT classification exceeded available resources. For
each row we separately classified an extracted ontology with HermiT
using individual reuse. A 14 s limit per STAR classification left 83
unfinished. For these we classified smaller subsets of the STAR module,
keeping axioms mentioning a seed class and those without ordinary named
classes. Positive consequences transfer by monotonicity. **No negative
answer came from these slices.**

| ORE | Intact STAR classifications | Smaller slices | Distinct named links | Missing from RustDL |
|---|---:|---:|---:|---:|
| 11196 | 14 | 49 | 6,555 | 0 |
| 11553 | 115 | 34 | 5,194 | 0 |

Counts are deduplicated within each ontology across all its classified
modules. They include both directions of equivalence and exclude self
and built-in pairs. No classified subset had an empty named class.
RustDL comparison closes direct links and equivalences and handles
empty subjects separately.

## Four minimal saturation gaps

These are diagnostic subsets of the source axioms. The original
ontologies declare both transitive directions and RustDL already
returns these four answers on the full inputs. Each reduced ontology
is consistent. HermiT confirmed each conclusion and rejected it after
every single logical axiom deletion (49 deletion checks). This proves
subset minimality, without claiming minimum size. The full RustDL
classifier also answers all four. With both witness switches enabled,
saturation alone misses all four until transitivity of BFO_0000050
is made explicit.

| Fixture | Logical axioms | Entailment |
|---|---:|---|
| 11196.named.owl | 7 | CL_1000359 ⊑ UBERON_0005636 |
| 11553.named.owl | 6 | UBERON_0000056 ⊑ UBERON_0005173 |
| 11196.core.owl | 18 | UBERON_0002126 ⊑ ⊥ |
| 11553.core.owl | 18 | UBERON_0002126 ⊑ ⊥ |

The named examples were mined from two-edge paths and existential
definitions. Both subjects are satisfiable. The bottom examples were
reduced independently from STAR modules around the earlier empty-class
finding by chunk deletion followed by single-axiom deletion in HermiT.

**Rule to implement.** For inverse roles P = BFO_0000050 and
H = BFO_0000051, transitive H implies transitive P. Reverse both
premises, compose H, then reverse the result. More generally, mirror
R ∘ S ⊑ T as inverse(S) ∘ inverse(R) ⊑ inverse(T). Resolve signed
role equivalences before indexing. A strict subrole of a transitive
role need not itself be transitive.

For the named cases, A ⊑ ∃P.B and B ⊑ ∃P.C now imply A ⊑ ∃P.C.
Combining that with the inherited type D fires D ⊓ ∃P.C ⊑ E.
The bottom cases also need occurrence-local inverse propagation.
A selected part of 2126 inherits its link back to 2126 and, by
transitivity, to 1896. The intermediate type 2308 is obtained via
7635 and 9662 on 11196, or via 2028 and 0955 on 11553 (UBERON
suffixes). The selected part then gains 9050 and 11775. Following
its required part reaches a witness part of both 0010 and 1017,
which the source forbids. Do not copy those local labels onto the
global filler. Restoring just P transitivity was sufficient in all
four cases. For the 5,632 traced pairs the evidence instead favors
improving countermodel search and sharing.

## Reproduction

Run from this directory with JDK 21, Python 3, ROBOT_JAR pointing to
a ROBOT jar containing OWLAPI and HermiT, RUSTDL_ORE_DIR pointing to
the original OFN files, and RESULTS pointing to the matching full
RustDL JSON outputs named 11196-1.json and 11553-1.json. The two TSV
manifests freeze the exact trace sample. Each line contains
classification scope, counterexample source, subject and candidates.
The obo: prefix expands to http://purl.obolibrary.org/obo/. A suffix
on finite selects a replay domain size. Row numbers start at zero.

```bash
set -eu
out=$(mktemp -d)
javac -cp "$ROBOT_JAR" -d "$out" ModuleAudit.java ClassifyModule.java
audit() { java -Xmx4g -cp "$out:$ROBOT_JAR" ModuleAudit "$@"; }
for id in 11196 11553; do
  src="$RUSTDL_ORE_DIR/ore_ont_$id.owl"
  audit check "$src" "$id"
  audit extract "$src" "$id" "$out/$id"
  j=0
  while read -r kind evidence rest; do
    file="$out/$id/$j.$kind"
    python3 classify.py "$file.ofn" "$out" > "$file.tmp"
    mv "$file.tmp" "$file.tsv"
    case "$evidence" in
      full) audit probe "$src" "$id" "$j" ;;
      module) audit probe "$out/$id/$j.star.ofn" "$id" "$j" ;;
    esac
    j=$((j+1))
  done < "$id.tsv"
  python3 compare.py "$id" "$RESULTS/$id-1.json" "$out/$id"
done
```

HermiT runtime varied with serialization order and JVM settings, especially
for rows 16 and 27 of 11196. The replay wrapper allows 30 s per attempt
and retries with two shuffled axiom orders in fresh processes. If those
attempts fail, a final 2 GiB process gets 300 s in original order.
The probe command checks one entire row. Treat any timeout or
unresolved output as unknown. The [extended replay](../../docs/inverse-witness-saturation.md#mirrored-chains-and-larger-countermodels) now checks all 5,632 pairs against the original
inputs, including the 17 rows that originally required finite search.
Use a release build and allow several minutes.

```bash
RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 RUST_MIN_STACK=33554432 \
cargo test --locked --release -p owl-dl-reasoner --lib \
  replay_module_counterexamples -- --ignored --nocapture
```

SHA-256 inputs

```
1cbb23dab9cca051b02114cb2744f742d06156480cb3fa51acb785f0d5437a8d  ore_ont_11196.owl
070c1fbc06385549f6788b2882c8cd9e44aa9e6d3afb3fc2a9a415c47ae8100e  ore_ont_11553.owl
53cd275c8e4c0dad1fc2c1c34174876795cd7d6b6926e1444adcbb0cb3c7ab26  robot.jar
```

### Timed walk coverage

Capture stderr from both classifications with `RUSTDL_TRACE_PAIRS=1`
and `RUSTDL_LOCAL_PROBE=1` under the same finite walk configuration.
Compare distinct checked local exclusions against the fixed manifest.

```bash
python3 scripts/ore-modules/coverage.py 11196 before.log after.log
```

A missing trace entry may reflect an unvisited branch or an earlier
prune. Gains and losses measure coverage by local probes alone.

### Fixed 622-pair replay

The two `*.residual.tsv` files freeze the pairs without a LOCAL record
in the repeat at ba45b158. Each row gives the root followed by its
targets, using the same OBO prefix as the larger manifests. There are
249 pairs on 11196 and 373 on 11553. The files are test inputs only.

With the original ORE files in `RUSTDL_ORE_DIR`, run from the project root.

```bash
RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 RUST_MIN_STACK=33554432 \
cargo test --locked --release -p owl-dl-reasoner --lib \
  profile_large_rows -- --ignored --nocapture
```

RESIDUAL reports how many pairs remain open after checked cache reuse
and the 150 ms small and 400 ms large searches. It runs in lexical
root order without extended retries. The separate ENCODE measurements
use cold solvers for roots with 40 or more targets. Fields are root,
domain size, clauses emitted, construction microseconds and estimated
atom table capacity in bytes. This excludes the solver, definition
caches and allocator overhead. Compare process peak RSS separately.

Use the same subset for timed local coverage with
`python3 scripts/ore-modules/coverage.py --residual 11553 before.log after.log`.

### Query order and deadline check

The two largest 11196 residual groups are UBERON_0001999 (106 targets)
and UBERON_0010956 (95). Run from the repository root with the original
ontology in `RUSTDL_ORE_DIR`.

```bash
RUSTDL_FINITE_INDEX=1 RUST_MIN_STACK=33554432 \
cargo test --locked --release -p owl-dl-reasoner --lib \
  replay_dense_roots -- --ignored --nocapture
```

This calls large probes directly with 400, 350 and 300 ms budgets in
both root orders. It retains solver slots but clears all checked evidence
between trials. The DENSE lines count exclusions verified against the
full source without the verification index. The test requires at least
one full verified row per root. Use the individual trial counts to
measure sensitivity, since wall time varies with load.

### Misses across two timed walks

The two 100 s walks at 6666bce missed 144 and 148 of the fixed 5,632
pairs in their LOCAL traces. The union in the two `.gaps.tsv` files
has 154 distinct pairs (82 on 11196 and 72 on 11553). These files
use the same grouped format as the 622-pair subset. Replay them with
the preceding test command, substituting `profile_walk_gaps` for
`replay_dense_roots` and setting `RUSTDL_COMPACT_SAT=1`. Inspect the
RESIDUAL counts. The test checks manifest sizes and reports timed
coverage without asserting a wall-clock threshold.

For full walks, use `RUSTDL_TIMING=1 RUSTDL_TRACE_PAIRS=1
RUSTDL_TRACE_EVIDENCE=1` alongside the finite walk flags. Compare
traces from the same original ontology, one classification per log.

```bash
python3 scripts/ore-modules/coverage.py --gaps 11196 before.log after.log
python3 scripts/ore-modules/coverage.py --gaps --evidence 11196 before.log after.log
```

The first command counts explicit LOCAL refutations. The second also
counts exclusions from the final verified label intersections. A target
absent from an intersection was absent in at least one checked model
of that root. Such evidence can precede the walk or arrive after a
timeout. It does not imply the walk visited or resolved the pair.

### Repeated recovery and resident memory

Use the original 100 s walk flags on the same input for each trace.
The following check intersects candidate coverage across three runs.
A missing pair in any candidate run fails the check. The baseline
trace is only used for comparison.

```bash
for id in 11196 11553; do
  python3 scripts/ore-modules/coverage.py --gaps --evidence --require-all \
    "$id" "baseline/$id.log" "run1/$id.log" \
    --repeat "run2/$id.log" --repeat "run3/$id.log" || exit 1
done
```

Build the CLI with `cargo build --locked --release -p owl-dl-cli
--features compact-allocator` for the optional mimalloc configuration.
For the corresponding standalone test, use the following build and
run the emitted test executable directly, with `RUSTDL_ORE_DIR` set.

```bash
cargo test --locked --release -p owl-dl-reasoner --lib --no-run --features mimalloc-tests
RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 RUST_MIN_STACK=33554432 \
  "$TEST_BINARY" replay_dense_roots --ignored --nocapture
```

Measure process peak RSS on the test executable alone. Alternate fresh
processes with the default build and inspect all twelve DENSE counts.
The test-only allocator feature never sets an allocator for library users.

On macOS and Linux, save the two release test binaries to distinct
paths and use the following command for three alternating pairs.

```bash
python3 scripts/ore-modules/dense_rss.py "$BASELINE_BINARY" "$TEST_BINARY"
```

This reports the median of process peaks, including ontology loading
and the twelve private-search trials, plus the number of fully
verified rows per process. It does not include compilation.

### Concurrent short-budget replay

Use the release test executable above with RUSTDL_ORE_DIR exported.
Each process checks 82 and 72 pairs against the two full sources in both
root orders with the original verifier. The fixed schedule allows
100 ms local, 300 ms large and 180 ms focused. The pooled replay lets
the large search continue until the shared 580 ms row deadline. Focus
gets at most 180 ms of any remainder. These are cooperative deadlines.

```bash
python3 scripts/ore-modules/contended.py "$TEST_BINARY" --workers 12 --rounds 3
python3 scripts/ore-modules/contended.py "$TEST_BINARY" --workers 20 --rounds 2
python3 scripts/ore-modules/contended.py "$TEST_BINARY" --workers 20 --rounds 5 --pooled
```

Add `--baseline "$BASELINE_BINARY"` to alternate launches between
builds, splitting the worker count evenly. Both binaries must include
the selected test. For 0615456 apply only the replay and profile_rows
test changes before compiling the baseline. A failing process stops at
its first incomplete source. Compare whole-process passes, since a
failure can leave later sources or orders untested. The script exits
nonzero for any candidate failure, including a missing test.

## Replaying large groups of undecided parents

The 11196.frontier.tsv file records the 31 pairs at UBERON_2001950
and 22 at UBERON_2001749 that timed out together in two separate
walks at e2ed0f2. Two more traces from 7988878 add 27 pairs at
UBERON_2001843 on 11196 and 18 at UBERON_0003210 on 11553.
The 11553 manifest also includes the 18 parents excluded in the
successful UBERON_0005412 batch at 093b78c. The 60 s walk at
4b4c926 adds all 91 local exclusions for UBERON_0005030 and 79
for UBERON_0007289. These include candidates cleared before the
final batch. The seven groups cover 286 pairs, separate from the
154 priority pairs.
The original UBERON_2001950 exclusion against Status remains in the
priority manifest. Run both checks for each ontology using traces produced with
`RUSTDL_TRACE_PAIRS=1` and `RUSTDL_TRACE_EVIDENCE=1`.

```sh
python3 scripts/ore-modules/coverage.py --frontier --evidence --require-all \
  11196 before.log after.log --repeat repeat.log
python3 scripts/ore-modules/coverage.py --gaps --evidence --require-all \
  11196 before.log after.log --repeat repeat.log
```

To test each group independently of the hierarchy walk, set
`RUSTDL_ORE_DIR` to the directory containing ore_ont_11196.owl and ore_ont_11553.owl and run

```sh
RUSTDL_FINITE_INDEX=1 RUSTDL_VERIFY_INDEX=1 RUSTDL_COMPACT_SAT=1 \
  RUST_MIN_STACK=33554432 cargo test --release --locked -p owl-dl-reasoner \
  --lib --features mimalloc-tests replay_frontier_groups -- --ignored --nocapture
```

The test clears shared evidence between groups and checks all requested
exclusions. Its wall-clock limits make it sensitive to machine load.

## Profiling roots skipped at the deadline

Enable both `RUSTDL_TRACE_PAIRS=1` and `RUSTDL_TRACE_UNVISITED=1`
in the timed classifier. Each UNVISITED record gives the class IRI,
saturation subsumer count, oracle kind, label count and number of
live earlier candidates in a finite row. The last field is meaningful
only for finite rows. Tracing incurs extra work after the deadline.
Use the same ontology file for the independent sample.

```sh
RUSTDL_PROFILE_INPUT="$RUSTDL_ORE_DIR/ore_ont_11196.owl" \
  RUSTDL_PROFILE_TRACE=after.log RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 \
  RUST_MIN_STACK=33554432 cargo test --release --locked -p owl-dl-reasoner \
  --lib --features mimalloc-tests profile_unvisited_roots -- --ignored --nocapture \
  >sample.log 2>&1
python3 scripts/ore-modules/unvisited.py after.log sample.log
```

The test takes the midpoint of each of up to 192 equal intervals in
trace order. It rebuilds ordinary saturation, then asks for a fresh
model excluding all names at lower saturation counts outside the root's
closure. It tries domains 4, 6 and 10 for 20, 40 and 100 ms respectively,
stopping at the first checked row. The probe does not reconstruct the
hierarchy or use its exact placement filters. A miss is inconclusive.
The summary script also accepts a trace alone.

## Inherited constraints on 11196

The two rows of `11196.inherited.tsv` record the 226 surviving candidates
per root after an unsuccessful joint search. To capture these groups, set
both tracing variables above and `RUSTDL_TIMING=1`. PENDING records show
the survivors of each batch of at least 64 candidates before individual
checks. Presence in the file makes no claim about entailment.

With `RUSTDL_ORE_DIR` set as above, replay the root witnesses with the
full model checker and a fresh evidence cache per group. Measure actual
walk coverage separately. Collect both logs with `RUSTDL_TRACE_EVIDENCE=1`
and `RUSTDL_TRACE_PAIRS=1`.

```sh
RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 RUST_MIN_STACK=33554432 \
  cargo test --release --locked -p owl-dl-reasoner --lib --features mimalloc-tests \
  replay_inherited_frontiers -- --ignored --nocapture
python3 scripts/ore-modules/coverage.py --inherited --evidence 11196 before.log after.log
```

For a slower diagnostic substitute `profile_inherited_survivors` in the
test command. This spends up to 4 seconds per remaining name per
domain (6, 8, 10 and 11). It skips targets already excluded by
a checked model. It prints any unresolved pairs as OPEN and fails
if any survive. This extra search is outside classification.
