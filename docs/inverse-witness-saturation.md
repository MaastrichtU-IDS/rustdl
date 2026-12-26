# Experimental inverse-role saturation

See the [26 December 2026 project handoff](handoff-2026-12-26-finite-fallback.md) for the current objectives, integration risks and proposed next experiments.

Enable with `RUSTDL_SAT_WITNESS=1`. The finite label experiment is separate
(`RUSTDL_FINITE_LABELS=1`). Both are disabled by default.

For each required edge, reason about one chosen occurrence of its target.
Only the occurrence inherits the consequences of the inverse edge. A
two-leg path can constrain the same leaf through both its incoming edge
and a composed edge. Roll consequences back to the root through the
actual path. Never add a local type to the global filler row. The pass is
incomplete and runs once between two ordinary worklist closures. It skips
proof recording.

The leaf cache lives within one frozen closure. A key contains the filler
and the entire incoming label sequence. The cached result precedes any
parent-specific roll-up. Only leaves with no additional outgoing edge
inputs are eligible. Retention stops at 65,536 entries or two million
32-bit words of vector capacity. The role-join table is separate.
RUSTDL_TIMING emits paths, cache hits, joins and phase times.

When a rewritten input requires a new seed, the rebuild receives the
preparation deadline. An interrupted worklist yields no usable seed and
the classifier reports incomplete preparation. The deadline is cooperative,
so work between polls and result serialization can exceed it.

## Regression tests

The seven OFN reductions reproduce the ORE 1066 and 11196 gaps with
abbreviated OBO IRIs. The full query list has 66 named subsumptions on
1066 and one unsatisfiable class on 11196. The dash denotes emptiness.
The tests call the witness pass directly without a tableau fallback.

```sh
cargo test --locked --release -p owl-dl-saturation --lib witness::tests
RUSTDL_ORE_DIR=/path/to/files cargo test --locked --release -p owl-dl-saturation --lib all_inverse_path_gaps -- --ignored
cargo test --locked --release -p owl-dl-reasoner --lib bounded_seed_rebuild
```

The external directory must contain ore_ont_1066.owl and ore_ont_11196.owl.
Their SHA-256 digests are shown below.

7d52216b52cce753114b14ba134475496b098912dc10c0ed0968916084f985e4  ore_ont_1066.owl
    1cbb23dab9cca051b02114cb2744f742d06156480cb3fa51acb785f0d5437a8d  ore_ont_11196.owl

## Matched evaluation

Local macOS ARM64 release run comparing c646313 with dcca580. Both flags
above were enabled in both arms. One Rayon thread per process, eight
concurrent jobs, 100 seconds per input and a 5 ms pair budget. Each
measurement is a single run. Other jobs overlapped.

| ORE | Witness seconds before | After | Cache hits | Timeout markers before | After |
|---|---:|---:|---:|---:|---:|
| 1066 | 0.648 | 0.448 | 633450 | 16285 | 16306 |
| 11196 | 2.512 | 2.101 | 489036 | 27250 | 27256 |
| 11553 | 1.364 | 1.175 | 337280 | 23056 | 23115 |
| 15695 | 8.182 | 7.095 | 923530 | 61438 | 61356 |

All four pairs agreed on hierarchy reachability, empty classes and
consistency status. All remained incomplete. Aggregate witness time fell
from 12.706 to 10.819 seconds. Summed process wall time was 401.11 and
402.43 seconds under those budgets. HermiT confirmed all 38,426 explicit
trusted SAT refutations in the new arm, including 2,374 unique to that arm.
This excludes implicit omissions and separate consistency decisions.

At 3 seconds, 179 of 181 original ORE pairs agreed. At 5 seconds, 23 of
24 synthetic stress pairs agreed. All differences involved incomplete
outputs. HermiT confirmed the 71 extra links on 11695 and three each on
7361 and stress case 10019. All three pairs agreed at 15 seconds.
On 7361, classification time fell from 27.63 to 15.01 seconds with a
15-second budget. Both arms reported incomplete preparation.

## Bounded finite-model coverage

Set `RUSTDL_FINITE_COVER=1` alongside `RUSTDL_FINITE_LABELS=1` to try
this policy on eligible inputs with a global deadline. It is off by
default. Unbounded runs retain the existing search policy.

* First reuse checked evidence from any element of a prior interpretation.
  Otherwise try two- and three-element domains with a combined 25 ms
  search budget. For each domain, temporarily exclude unproved named
  classes at the root. If those assumptions are inconsistent, retry
  without the extra exclusions while time remains. Neither a failed
  search nor a timeout proves anything. The wedge gets a short fallback
  probe. Deadlines are cooperative.
* Validate candidate interpretations against every source axiom. For a
  class C, intersect the named labels of observed elements in C. Each
  omitted name has a concrete counterexample to subsumption. An included
  name might simply coincide with C in the observed models.
* Skip the parent search only when saturation already entails every name
  in this intersection. Use known parents from earlier tiers for placement
  and retain the full saturation seed for same-tier equivalences. The
  remaining classes keep the ordinary walk and timeout accounting.

With `RUSTDL_TIMING=1`, the COVER line gives the number of verified rows
considered by this policy, those closed by saturation, and the number of
timeout markers before and during the hierarchy walk. The first two
counters are inactive when the policy is off. Later sweeps may add
markers. A marker can represent a cut class probe or an unfinished walk,
so counts do not measure the number of missing entailments.

### Matched coverage experiment

One release binary from d17ca3c, same finite and witness flags as above,
alternating launch order, one Rayon thread per job, eight concurrent jobs,
100 s global and 5 ms pair budgets. Only the coverage flag changed.
Build and test jobs overlapped. These are single-run progress measurements.

| ORE | Timeout markers off | On | Verified rows on | Closed rows on |
|---|---:|---:|---:|---:|
| 1066 | 16505 | 15072 | 13239 | 1950 |
| 11196 | 27267 | 22895 | 6623 | 1308 |
| 11553 | 23167 | 22452 | 2643 | 1252 |
| 15695 | 61759 | 60786 | 4937 | 682 |

All four pairs agreed on nonreflexive reachability, empty classes and
consistency status. All remained incomplete. Aggregate timeout markers
fell from 128698 to 121205. Of that reduction, 6896 came before the walk
and 597 during it. Checked models increased from 7734 to 13125. HermiT
confirmed all 2361 explicit trusted SAT refutations in the enabled arm,
including 1392 unique to it, and all 31075 in the baseline. This excludes
implicit omissions and separate consistency decisions.

The original ORE sample agreed on 180/181 inputs at 3 seconds. On 7361,
initial saturation timed out before coverage ran and the enabled process
returned 181 more links. At 5 seconds 23/24 synthetic stress pairs
agreed. On stress input 10019, which did not enter finite search, the
enabled process gained one link and lost two. HermiT confirmed all 184
links in the symmetric differences. Only two original inputs reached the
new coverage walk, compared with 21 stress inputs. On those two originals
the 15-second runs agreed, with timeout markers falling from 7547 to 4772
on 5260 and 7545 to 4770 on 7712. No completeness claim follows from
agreement under a deadline.

Both discrepant inputs agreed at 15 seconds and retained every link
from either short-budget run. Both still reported incomplete results.

## Earlier-tier parent checks

Add `RUSTDL_FINITE_WALK=1` to the coverage configuration to try this
bounded experiment. Before a class enters the hierarchy, only previously
placed classes can be its parents in this walk. These have strictly
smaller saturation counts. Unplaced peers and later tiers remain in scope
for the usual matrix and sweep work.

For up to 40% of the remaining walk budget, query sets of unresolved
earlier candidates together on a three-element domain. A checked model
can refute multiple pairs. Joint failure says nothing about any individual
pair. In particular, if A implies B or C, excluding both can fail even
though neither follows alone. Each query has a cooperative 18 ms limit.
Intersect newly verified evidence across all elements and retain the
ordinary walk for unresolved rows. Class-probe timeout markers already
recorded before the walk are preserved.

### Matched walk experiment

The same 100-second protocol as the coverage experiment compared the
two settings of the walk flag, with finite labels, coverage and inverse
witnesses enabled in both arms. The executable predates only a test and
documentation changes from the final revision. Build and test work
overlapped the run.

| ORE | Walk markers off | On | All markers off | On | Verified joint models |
|---|---:|---:|---:|---:|---:|
| 1066 | 15541 | 10192 | 15545 | 10198 | 3551 |
| 11196 | 15369 | 12744 | 22751 | 20143 | 1764 |
| 11553 | 13249 | 11263 | 22444 | 20458 | 996 |
| 15695 | 33054 | 31864 | 59504 | 58317 | 499 |

The walk verified 6810 joint models. Rows fully settled by saturation and
checked evidence increased from 5317 to 12280. A further 1177 rows needed
no earlier-tier tests. Overall markers fell from 120244 to 109116, with
identical hierarchy reachability, empty classes and consistency status.
Both arms used about 402.6 summed process seconds. The reduced count may
reflect changes in which probes fit, and is not a count of recovered
entailments. All four results were incomplete.

HermiT confirmed all 2320 explicit trusted SAT refutations in the baseline.
The enabled run recorded zero such events. Separate consistency trust
remains, and consistency was undetermined on 15695.

The 3-second original sample agreed on 180/181 pairs and the 5-second
stress sample on 23/24. The enabled arm omitted nine true links on 11695
during initial saturation and two on stress input 10019 where the finite
walk was inactive. HermiT confirmed all eleven. Both inputs agreed at
15 seconds, with all eleven restored. Only 5260 and 7712 entered the
new walk in the original sample, compared with 21 stress inputs.
At 15 seconds those two original pairs still agreed, with timeout markers
falling from 4924 to 3311 and from 4923 to 3303 respectively.

## Indexed selection for finite queries

Set `RUSTDL_FINITE_INDEX=1` with finite labels to enable the index.
It is off by default. Construction first saturates the one-element
abstraction without a query root. Every guard is monotone in the marked
names. When an additional name becomes marked, only guards mentioning
that name can change. A query copies the two base bitmaps and follows
these dependencies until no new names are marked. Iterating the active
bitmap preserves the original SAT input order. No root-specific marks
survive the query. The independent model checker still evaluates the
entire source ontology.

The `indexed_selection` tests compare both bitmaps, including axioms
that add no names. Run the corpus test with `RUSTDL_ORE_DIR` pointing
to the directory containing `ore_ont_15695.owl` and pass
`-- --include-ignored --nocapture` to the filtered release test.
Every 64th class (512 roots) matched. The scan took 4.07 s and the
indexed queries took 76.6 ms in total, excluding index construction,
emission of the ordered list, solving and verification.

### Matched index experiment

The 100 s coverage protocol above used a single binary with the walk
enabled in both arms. Only the index flag varied. The binary predates
test-only additions. Compilation, tests and a discarded batch overlapped
part of this single run. Treat the results as progress under a deadline.

| ORE | Markers off | Markers on | Verified models off | Verified models on |
|---|---:|---:|---:|---:|
| 1066 | 10224 | 9586 | 10786 | 12047 |
| 11196 | 20449 | 19021 | 4453 | 5603 |
| 11553 | 20471 | 20184 | 2387 | 2552 |
| 15695 | 58825 | 54085 | 2226 | 5288 |
| Total | 109969 | 102876 | 19852 | 25490 |

All four retained the same hierarchy closure, unsatisfiable classes
and consistency status. All remained incomplete, with consistency
undetermined on 15695. Summed elapsed times were 401.10 and 401.12 s.
HermiT confirmed the only explicit trusted SAT event, in the indexed
1066 run, by finding CL_0005012 satisfiable outside CL_0002371.

On 15695 the selection timer (including list emission) fell from
19.08 s for 2376 calls to 0.83 s for 5296. Time before label probes
was 41.91 vs 41.85 s, including initial saturation of 35.77 vs 35.68 s.
Verification grew from 12.81 s for 2365 calls to 29.20 s for 5342,
roughly 5.4 ms per call in both arms.

The 3 s ORE sample agreed on 179/181 pairs (149 complete in both arms).
Both arms expired during initial saturation on 11695 and 7361. The
indexed arm omitted 9 and 116 links respectively. HermiT confirmed all
125 entailments. At 15 s both arms restored all 125 and agreed, though
still incomplete. The 5 s stress sample agreed on 24/24 pairs (17
complete in both arms). Finite queries ran in the indexed arm on just
two original inputs and 21 stress inputs. At 15 s the two originals,
5260 and 7712, agreed with markers falling from 2655 to 2205 and
2648 to 2204 respectively.

## Indexed verification of finite models

`RUSTDL_VERIFY_INDEX=1` enables a separate, optional source-axiom
index. It uses only the parsed document and the concrete interpretation.
It never uses SAT reachability, selected axioms or the saturation result.

For an expression to be nonempty, a named conjunct must be nonempty.
Likewise an existential or a positive minimum restriction requires a
nonempty filler somewhere in the domain. Apply these implications
recursively to choose one necessary name where possible. Absence means
the **entire** class bitmask is zero, including all non-root elements.
A missing name in the concrete class map also denotes the empty set.

* Skip a subclass axiom only when this proves its left side empty.
* For equivalence and disjointness require a name for each operand and
  skip only when all operands are provably empty.
* Unions, complements, maxima, zero minima and built-ins do not supply
  necessary names. Check every unguarded axiom, assertion and role axiom
  normally. Domain and bitmask validation still precede axiom checking.

The small regression enumerates 1024 assignments to three classes and
one binary relation on two elements, evaluating each omitted axiom
directly. The ignored `verify_index_matched_inputs` test uses
`RUSTDL_ORE_DIR` and checks candidates against a full scan in test builds.
With indexed selection, 40 ms per query and up to 256 sampled roots
per input, 690 models passed verification across the four inputs.
No disagreement was observed. Test builds also evaluate the full
document before publishing a model, so use the CLI for timings.

### Matched verifier experiment

Same single-binary 100 s protocol, with indexed selection enabled in
both arms. Only `RUSTDL_VERIFY_INDEX` varied. Build and test activity
overlapped the run. All results were incomplete.

| ORE | Markers off | Markers on | Verified models off | Verified models on |
|---|---:|---:|---:|---:|
| 1066 | 9828 | 11473 | 12187 | 12187 |
| 11196 | 18462 | 17772 | 5896 | 6478 |
| 11553 | 20118 | 20074 | 2586 | 2616 |
| 15695 | 53000 | 20534 | 6069 | 29511 |
| Total | 101408 | 69853 | 26738 | 50792 |

Hierarchy closure gained seven links on 15695 and lost none on any
input. HermiT found all seven EHDAA2 subclasses unsatisfiable outside
BFO_0000004. Empty classes and consistency status agreed, including
undetermined consistency on 15695. Neither arm recorded explicit
trusted SAT refutations. Summed elapsed times were 401.15 vs 401.20 s.

On 15695 the index took 2.4 ms to build, with 112729 guarded axioms
and 736 unconditional ones. Verification went from 33.20 s for 6122
calls to 4.58 s for 29764 calls. Encoding and solving now account
for 13.72 s and 12.33 s respectively in the indexed arm.

On 1066 the remaining walk after joint-model queries grew from
50.2 to 70.5 s. Finite prunes rose from 52655 to 74248. A skipped
class costs one marker whereas an attempted class can incur multiple
pair timeouts. More markers therefore warrant investigation but do
not imply more missing links. The two closures agreed.

The 3 s ORE sample agreed on 181/181 pairs (147 complete in both).
The 5 s stress sample agreed on 23/24 (16 complete in both). On 10019
the indexed arm missed SulfoxideGroup below SulfinicAcidGeneralGroup.
HermiT confirmed the link. Finite search was inactive there. At 15 s
both arms recovered it and agreed, still incomplete. Finite queries
ran on just two original and 21 stress inputs. The two originals,
5260 and 7712, still agreed at 15 s but markers increased from 2185
to 2436 and 2176 to 2432 respectively.

## Compact SAT encoding and hierarchy diagnostics

`RUSTDL_COMPACT_SAT=1` is optional and off by default. In a subclass
implication the encoder can place negated left conjuncts and positive
right disjuncts directly in one clause. A right existential contributes
one disjunct per successor, each defined as edge AND filler. Nested
existentials, minimum one and maximum zero use the same disjunction
(with negation for maximum zero). Other thresholds retain the counting
recurrence. This preserves self-loops and sharing of witnesses.

Class atoms are also retained in variable creation order. This removes
role and auxiliary variables from assumption construction and avoids
sorting. The root remains first and the optional joint exclusions stay
after the retry boundary. Only independently verified interpretations
can contribute evidence.

`compact_sat_matches_concrete_interpretations` fixes the original atoms
of each of ten axioms under 1024 assignments over two elements. It checks
both encodings for satisfiability against the concrete evaluator and
compares the two ordered assumption lists and retry boundaries.

With timing enabled, `SAT_CNF` counts newly emitted axiom clauses,
excluding solver initialization and learned clauses. The assumptions
timer is included in encoding time. `WALK_STOPS` separates classes
skipped on entry after the deadline, frontiers interrupted mid-walk,
and other pair timeouts within the walk. These diagnostics leave
the completeness flag and the existing timeout accounting unchanged.

### Matched compact SAT experiment

One release binary with both indexes, finite labels, coverage, the
joint walk and inverse witnesses enabled. Only the compact flag varied.
The 100 s global and 5 ms pair limits, one Rayon thread per job and
eight concurrent jobs were unchanged. Builds and tests overlapped.
The binary predates test-only additions and lint-only edits.

| ORE | Markers off | Markers on | Verified models off | Verified models on |
|---|---:|---:|---:|---:|
| 1066 | 11601 | 11994 | 12188 | 12173 |
| 11196 | 17542 | 15706 | 6704 | 8184 |
| 11553 | 20066 | 19992 | 2621 | 2692 |
| 15695 | 28464 | 17645 | 25930 | 32286 |
| Total | 77673 | 65337 | 47443 | 55335 |

All four agreed on hierarchy closure, unsatisfiable classes and
consistency status. Both arms retained all seven gains on 15695 and
all 67 inverse-path links on 1066. Both recorded zero explicit trusted
SAT refutations. All four remained incomplete, with consistency
undetermined on 15695. Summed elapsed times were 401.29 and 401.31 s.

On 15695, encoding averaged 471 vs 396 microseconds per call, including
32 vs 16 microseconds for assumptions on calls reaching that stage.
Solving averaged 437 vs 328 microseconds. The workload changed as
more queries fit. Encoding calls rose from 27472 to 35666 and total
encoding time rose from 12.95 to 14.14 s. Solving took 12.00 vs 11.68 s.
Pre-walk cuts fell from 7715 to 20 and unvisited walk classes fell
from 19832 to 16331.

On 1066 the compact arm had 5396 unvisited classes vs 5455, one
interrupted frontier in each arm, and 6595 individual pair timeouts
vs 6143. This accounts for all 393 additional markers.

Repeating the earlier verifier-only comparison on 1066 with compact
SAT disabled gave 5580 vs 5482 unvisited classes, one interrupted
frontier each and 4335 vs 5943 pair timeouts. Closure was identical.
More time for individual tests can increase the marker count even
as fewer classes go unvisited.

### Differential checks

At 3 s all 181 original pairs agreed on closure and unsatisfiable
classes, 179 also agreed on consistency status and 148 completed in
both arms. On 5260 and 7712 the baseline reported undetermined
consistency and the compact run reported consistent. This persisted
at 15 s. Both hierarchies remained incomplete. HermiT confirmed
consistency for both ontologies. In separate paired 3 s and 15 s
audit runs, HermiT confirmed all 498 distinct refutations counted
per ontology (251 and 247 respectively). The compact arm added 4
refutations at 3 s and 17 at 15 s relative to those audit baselines.
The audit runs had tracing enabled, so their exact sets can differ
from the untraced comparisons.

At 5 s the stress sample agreed on 23/24 pairs (17 complete in both).
On 10019, where finite search was inactive, the compact arm omitted
one link and added two. HermiT confirmed all three entailments and
both arms returned all three at 15 s, still incomplete.

## Relaxed parent queries and walk ordering

Two independent options build on `RUSTDL_FINITE_WALK=1`. Both default
to off.

* `RUSTDL_PARENT_RETRY=1` retries a failed joint parent query at most
  six times after a second-pass solve. Failed groups are queued until
  all first attempts have run. Both passes share the existing two-fifths
  allocation for group queries. Each revisit checks the latest evidence
  before starting another 18 ms bounded query. A SAT conflict identifies
  one optional exclusion to remove, preferring the last such literal
  in assumption order. The root, all inactive-class assumptions and
  at least one exclusion stay in place. A conflict says nothing about
  subsumption. Only a verified interpretation contributes evidence.
  A candidate left in the returned row still needs ordinary checking.
  As before, evidence from all elements can narrow other rows.
* `RUSTDL_WALK_ORDER=1` stably orders classes within each tier by the
  number of earlier-tier candidates left in the finite row after
  saturation and verified exclusions. Classes without a verified row
  follow those with one. Ordering never removes a candidate or moves
  a class across a tier boundary.

`PARENT_RETRY` reports additional solves and verified recoveries.
`WALK_TESTS` counts label-cache passes, misses and tableau calls inside
the hierarchy walk. A verified recovery may only narrow a row and
need not settle it. The regression tests cover a required parent, a
disjunction needing two different witnesses, solver reuse, expiry and
exhaustion of the six-retry limit.

### Why a second pass

The initial experiment retried conflicts immediately. On 1066 the
combined settings reduced unvisited classes from 5405 to 4403 and
pair timeouts from 6413 to 5875. On 15695 the number of unvisited
classes rose from 17386 to 18232. The extra solves competed with first
attempts. The revised implementation gives first attempts priority.
All figures below use fresh paired runs of the revised implementation.

### Matched deferred retry experiment

The paired 100 s compact SAT protocol enabled both indexes, compact
encoding, inverse witnesses, finite labels, coverage and joint parent
queries in both arms. Only the two new flags changed. Build, tests and
two additional 1066 jobs overlapped. These are single runs.

| ORE | Markers off | Markers on | Unvisited off | Unvisited on | Pair cuts off | Pair cuts on |
|---|---:|---:|---:|---:|---:|---:|
| 1066 | 11505 | 9181 | 5405 | 4384 | 6097 | 4794 |
| 11196 | 16869 | 16878 | 9942 | 9935 | 1788 | 1791 |
| 11553 | 20025 | 20009 | 9242 | 9217 | 1905 | 1916 |
| 15695 | 19137 | 18722 | 17759 | 17427 | 972 | 1000 |

Markers include pre-walk and sweep cuts. Unvisited and pair cuts
cover the hierarchy walk only. Total markers went from 67536 to
64790 and verified models from 52689 to 55937. Summed elapsed time
was 401.23 s in both arms. All four closures, empty classes and consistency
statuses matched, retaining all 67 inverse-path links and the seven
additional links on 15695. All were incomplete. Consistency remained
undetermined on 15695. Neither arm recorded explicit trusted SAT
refutations on these four inputs.

Only 1066 recorded relaxed solves. Its 25782 additional SAT solves
produced 2367 verified models after relaxation. Group time rose from
18.43 to 33.31 s. The number of finite prunes increased from 83122 to
151811. With only ordering enabled on 1066 there were 11435 markers,
versus 9230 with only retries. The retry effect is larger here.
The small differences due to ordering alone do not establish a
reliable improvement.

### Broader comparison

All 181 original ORE pairs agreed at 3 s, with 147 complete in both
arms. Only 5260 and 7712 entered finite search. In separate paired
audit runs on these inputs at 3 and 15 s, HermiT confirmed all 484
distinct refutations counted per ontology (241 and 243). The new
settings produced 57 refutations absent from the corresponding
baseline at 3 s and eight at 15 s. Both audited pairs agreed on
closure, empty classes and consistency status at each limit.

At 15 s the untraced follow-ups on 5260 and 7712 agreed, with markers
falling from 2491 to 1783 and 2489 to 1781 respectively. The 5 s stress
comparison agreed on 23/24 pairs (17 complete in both arms). On 10019
the enabled run omitted two links and added one. Finite search was
inactive there. HermiT confirmed all three links. Both arms returned
all three with a 15 s budget and agreed, still incomplete.

## Sharing the hierarchy probe deadline

`RUSTDL_SHARED_PAIR_BUDGET=1` is an opt-in change to the top-down
walk with a per-pair timeout. Previously the wedge and main tableau
could each start a new local budget. Compute one absolute deadline on
entry, capped by the global deadline. Snapshot work counts against
the same budget. If the wedge gives no accepted verdict and the
budget has elapsed, record the pair as undecided and skip fallback
initialization. Otherwise the tableau receives the remaining time.
An unattempted fallback does not contribute to the rescue-rate gauge.
Sweeps and calls without a per-pair limit keep their existing behavior.

With `RUSTDL_TIMING=1`, `PAIR_COST` reports wedge calls, bounded
fallback calls, their respective elapsed microseconds and the count
of expired fallbacks skipped by the shared limit. These timers exclude
cache and traversal overhead. Deadline polling is cooperative, so the
measured duration can exceed the nominal limit. The regression test
checks local and global expiration, exact undecided-pair accounting
and both positive and negative verdicts with time remaining.

### Matched shared-budget experiment

Single release binary, one Rayon thread per job, eight concurrent jobs,
100 s global and 5 ms pair limits. Both arms enabled witness saturation,
finite labels, coverage, the walk, both indexes, compact SAT, parent
retries and ordering. Only the shared budget varied. Test and build work
overlapped the run. The binary predates only the regression test.

| ORE | Mean ms off | Mean ms on | Probes off | Probes on | Unvisited off | Unvisited on |
|---|---:|---:|---:|---:|---:|---:|
| 1066 | 11.71 | 5.49 | 5194 | 11077 | 4367 | 3943 |
| 11196 | 11.98 | 5.47 | 1812 | 3970 | 9881 | 9853 |
| 11553 | 11.86 | 5.78 | 1919 | 3933 | 9215 | 9184 |
| 15695 | 17.53 | 6.96 | 1235 | 3132 | 16049 | 15919 |

Mean cost is summed wedge and bounded fallback time divided by wedge
calls. These runs reached different pairs. On 11196 the baseline spent
9.98 s in the wedge and 11.73 s in the tableau. On 11553 it spent
10.96 and 11.80 s respectively. On both, every individual walk probe
timed out in both arms. With sharing, the wedge used the full budget
and the fallback never started. Spending less per attempt let the walk
visit 28 and 31 additional classes respectively. It did not yield any
additional conclusions. More individual pair cuts raised overall
markers across the four inputs from 62659 to 74051.

All four hierarchy closures, empty classes and consistency statuses
agreed. All four classifications remained incomplete. Both retained the
67 inverse-path links on 1066 and the seven additional links on 15695.
Consistency remained undetermined on 15695. Neither arm emitted explicit
trusted SAT refutations on the four inputs. Summed elapsed times were
401.23 vs 401.22 s. Keep this option experimental since another input
could depend on a fallback that now receives less time.

Separate 3 s and 15 s traced comparisons of 5260 and 7712 agreed.
HermiT confirmed all 400 distinct trusted SAT refutations counted
per ontology (201 and 199 respectively). These included 11 absent
from the paired baselines at 3 s and 10 at 15 s.

The original 3 s ORE sample agreed on 180/181 pairs (150 complete
in both arms). On 7361 both arms expired during initial saturation
before the walk. The enabled arm returned 234 additional links.
HermiT confirmed all 234. Both arms returned them and agreed at
15 s, still incomplete. All 24 stress pairs agreed at 5 s, with 17
complete in both arms. The four 15 s follow-up pairs also agreed.

## Local countermodels during the hierarchy walk

Enable `RUSTDL_LOCAL_PROBE=1` with finite labels, coverage, the walk
and a global deadline. This option is off by default. For an unresolved
pair in a finite or unknown row, first retrieve the latest verified
evidence for the source class. Seek a model excluding the unresolved
earlier-tier candidates together at element zero. Skip known saturation
consequences and exclusions already witnessed. Try four elements for
up to 50 ms, then six for up to 100 ms. Each domain has its own reusable
solver. The query-local assumptions can be relaxed on conflicts, then
dropped back to the required prefix. Neither conflicts nor finite
search failure can certify a subsumption.

The first such pair initializes a row cache, including on failure.
Search time is capped by the global deadline, 150 ms and up to 30
pair allowances when configured. For a known row the allowance count
is also capped by the number of remaining candidates. This is a shared
row preparation cost in addition to the ordinary pair budget. Each
verified model can narrow the source row and other classes on any
domain element. A missing class in the intersection of verified rows
has a counterexample. Every unresolved candidate still uses the
ordinary probe while time remains.

`RUSTDL_TIMING=1` reports local search rows, refuted pairs and elapsed
microseconds. `RUSTDL_TRACE_PAIRS=1` additionally emits tab-separated
`LOCAL` (new refutation) and `PAIR` (ordinary walk probe) records with
both class IRIs. The trace is optional and can be large.

### Matched local inference experiment

Same single-binary 100 s global and 5 ms pair protocol, shared pair
budget enabled in both arms. Both emitted pair traces. Only the local
probe flag varied. Build and test activity overlapped. The measured
binary predates tests, an equivalent candidate-filter refactor and a
diagnostic correction separating local solves from parent retries.

| ORE | Baseline probe timeouts | Those refuted locally | All local refutations | Remaining probe timeouts | Total markers off | On |
|---|---:|---:|---:|---:|---:|---:|
| 1066 | 10602 | 8874 | 41174 | 6913 | 14589 | 8671 |
| 11196 | 3712 | 3217 | 11075 | 2765 | 17895 | 16711 |
| 11553 | 3779 | 2751 | 6389 | 2853 | 21805 | 20735 |
| 15695 | 3199 | see below | 49452 | 1771 | 19601 | 16720 |

On 15695 seven of 3206 baseline probes returned verdicts. The traces
identify 3172 of the 3206 as locally refuted in the other run but
do not identify the seven individually. The other inputs had zero
ordinary probe verdicts in both arms. On 11196 and 11553 the enabled
walk reached every pair in the baseline trace. Local models refuted
5968 of those 7491 pairs. Additional pairs reached later in the walk
also contribute to the last four columns. Local preparation took
4.85 s for 313 rows on 11196 and 5.42 s for 248 rows on 11553.

The four hierarchy closures, empty classes and consistency statuses
agreed. All four stayed incomplete. The seven links on 15695 and all
67 inverse-path links on 1066 were retained. No explicit trusted SAT
refutations were recorded on the four inputs. Summed elapsed times
were 401.25 and 401.24 s. These are negative decisions on individual
pairs, not additional positive hierarchy links.

### Replay and differential checks

To reconstruct countermodels, set `RUSTDL_ORE_DIR` to the input
directory, `RUSTDL_PAIR_TRACES` to a directory with `11196-1.log` and
`11553-1.log` from the enabled arm, and enable indexed selection and
compact SAT. Run the ignored `replay_local_refutations_with_full_checker`
release test. It starts with a new source, disables indexed verification
and checks every source axiom. Single-target retries can use more time
than live probes. All 11075 and 6389 local refutations respectively
were reproduced. HermiT independently confirmed all 6389 on 11553.
Its 11196 batch exhausted the Java heap. It confirmed the one pair
requiring an extended replay individually. The external check did
not cover all local refutations on 11196, 1066 or 15695.

At 3 s, 179/181 original pairs agreed, 147 complete in both arms.
On 7361 the enabled run added 332 links and on 9835 it missed 49.
Both arms expired during initial preparation on both inputs. HermiT
confirmed all 381 links and both arms returned them at 15 s, still
incomplete. At 5 s all 24 stress pairs agreed (16 complete in both).
In separate traced 3 s and 15 s runs on 5260 and 7712, HermiT
confirmed all 362 distinct trusted SAT refutations counted per input.

## Revisit changed witnesses for positive subsumption

Set `RUSTDL_POSITIVE=1` together with `RUSTDL_SAT_WITNESS=1`.
Both switches default off. After the first witness pass and ordinary
closure, revisit one- and two-edge paths touching a class whose number
of outgoing facts, number of labels or bottom status changed, including
newly allocated rows. Rebuild the caches against the new frozen closure.
The selection is incomplete. For example, a remote dependency might
change without changing any row on a particular path. The second pass
uses the same deadline and the same sound roll-up rules as the first.
Finite model search failure never supplies a positive premise.

For example, B requires an s-successor C. Its inverse edge implies K at
that occurrence of C, so B gains D from the rule ∃s.K ⊑ D. Now revisit
A ⊑ ∃r.B. The inverse edge gives the selected B a local label P. Given
P ⊓ D ⊑ G and ∃r.G ⊑ H, infer A ⊑ H. The regression test checks that
neither P nor G leaks to arbitrary instances of B, and another root
requiring B need not inherit H. HermiT confirmed the positive result,
satisfiability of A and all four negative controls on this example.

### Matched runs

Same flags as the local-probe experiment with local probes enabled in
both arms. Only the positive switch varied. Each arm ran with one
reasoning thread and a 100 s deadline. Timings include concurrent jobs.

| ORE | Empty classes off → on | Additional pass (s) | Timeout markers off → on |
|---|---:|---:|---:|
| 1066 | 0 → 0 | 0.32 | 8287 → 8407 |
| 11196 | 735 → 736 | 1.43 | 17910 → 17938 |
| 11553 | 576 → 577 | 0.75 | 20857 → 20826 |
| 15695 | 0 → 0 | 6.71 | 28879 → 30775 |

HermiT checked each original ontology for consistency and directly
confirmed that UBERON_0002126 is unsatisfiable in both 11196 and 11553.
This is the only new conclusion on each. The serialized closure omits
13 and 12 former pairs respectively, all from the newly empty class.
Every one still follows via bottom. There were no new named links
between satisfiable classes and no other lost pairs. All 67 inverse
path conclusions on 1066 and the earlier gains on 15695 were retained.
All four remained incomplete, with consistency undetermined on 15695.
The extra work on 15695 argues for keeping the switch experimental.
Full HermiT classification exhausted a 5 GiB Java heap on each target,
so these checks establish the new answers only, not completeness.

### Broader differential and independent checks

At 3 s, all 181 pairs agreed on closure, empty classes and consistency
status. Both arms finished on 152. At 5 s, 23 of 24 stress pairs agreed,
17 complete in both arms. On 10019 the enabled arm returned three more
links. HermiT confirmed all three and both arms recovered all three at
15 s while still incomplete. The second pass emitted no rows on this
input, so the short-run difference is not evidence of additional
inference. Separate traced 3 s and 15 s runs on 5260 and 7712 produced
113 and 114 distinct trusted SAT refutations respectively. HermiT
confirmed all 227.

Run the saturation library tests filtered by `inverse_path` with
`--include-ignored` and `RUSTDL_ORE_DIR` pointing to the ORE files
to exercise the two new cases alongside the seven reductions and
the 67 previously recovered conclusions.

## Mirrored chains and larger countermodels

Two independent opt-in switches extend the preceding experiment.

* `RUSTDL_INVERSE_CHAINS=1` adds named binary chain rules before the
  saturation worklist starts. For R ∘ S ⊑ T, it indexes the original
  orientation and inverse(S) ∘ inverse(R) ⊑ inverse(T). Each named
  replacement requires inclusion in **both** directions in the signed
  hierarchy. This also transfers transitivity across a declared inverse.
  A strict subrole does not inherit transitivity. Existing triples are
  deduplicated and alias expansion stops after 16,384 candidate products.
  Proof recording skips this pass because the existing provenance table
  cannot cite the inverse premises. `INVERSE_CHAINS` reports additions
  and whether expansion reached its cap.
* `RUSTDL_LARGE_PROBE=1` extends the deadline-bounded local finite walk.
  On the first candidate left open after a small row, try a single
  additional row search with 8 and 12 elements (normally 145 and 255 ms,
  with a separate schedule for dense encodings described below). The budget is capped at 400 ms and the
  remaining global time. With a known row the per-pair allowance times
  its remaining candidate count also bounds this search. The existing
  4- and 6-element row retains its own budget. Neither switch changes
  default behavior.

A source leases solver state by domain size. At entry to the large
probe walk it releases idle preparation solvers for sizes 2, 3, 10 and
16. It keeps checked evidence and reuses the 4, 6, 8 and 12 slots. Root and candidate
literals are temporary assumptions. A conflict can relax optional
exclusions, never the required prefix. Only an independently checked
interpretation can exclude a parent. Every element contributes to the
shared evidence cache. Neither failure nor finite UNSAT proves a link.
`LARGE_PROBE` counts row attempts, verified results, solver leases that
reused state, and elapsed microseconds. A verified row need not remove
every candidate. More retained solver state can raise peak memory.

### Regression protocol

With the two new switches, `RUSTDL_SAT_WITNESS=1` and
`RUSTDL_POSITIVE=1`, saturation alone recovered the four
[HermiT-minimal examples](../scripts/ore-modules/README.md).
Disabling only inverse chains reproduced all four misses.
The unit controls check reversed leg order, aliases, strict subroles,
duplicate suppression, expiring budgets, insufficient domains and
changing exclusions across solver reuse.

Run the full replay from the repository root with the original OFN
files in `RUSTDL_ORE_DIR`. The two manifests capture a fixed population
across runs, even when the timed walk visits different branches.

```bash
export RUSTDL_SAT_WITNESS=1 RUSTDL_POSITIVE=1 RUSTDL_INVERSE_CHAINS=1
export RUSTDL_FINITE_INDEX=1 RUSTDL_COMPACT_SAT=1 RUST_MIN_STACK=33554432
cargo test --locked --release -p owl-dl-saturation --lib inverse_ -- --include-ignored
cargo test --locked --release -p owl-dl-reasoner --lib replay_module_counterexamples -- --ignored --nocapture
```

The replay uses the full source checker with indexed verification
disabled. Each row first consumes existing evidence, then allows up to
150 ms for the small schedule and 400 ms for the large one. It gives
unresolved groups longer fresh searches, using the audit size hints
only at this last step. Counters attribute each pair to the first
stage that eliminates it. The timed walk can grant shorter budgets
and its candidate sets differ, so these counts are separate from
live benchmark results.

### ORE measurements, 25 December 2026

The initial schedule tried 8, 10, 11 and 12 elements for up to 145,
90, 80 and 85 ms respectively. All four named/core reductions changed from missing to derived with
inverse chains enabled in saturation alone. The replay verified all
5,632 non-subsumptions against the original ontologies in 195.6 s.

| ORE | Cached | Small | Large | Extended | Total |
| --- | ---: | ---: | ---: | ---: | ---: |
| 11196 | 138 | 732 | 1,495 | 403 | 2,768 |
| 11553 | 501 | 309 | 1,357 | 697 | 2,864 |

For the matched comparison, both arms used the previous positive and
local finite walk configuration. Only RUSTDL_INVERSE_CHAINS and
RUSTDL_LARGE_PROBE changed together. Each process used one Rayon
thread and a 100 s budget. Processes ran concurrently on a shared host.
The repeat run gave the following class-pair timeout counts and peak
resident memory. The last column counts fixed replay pairs refuted
by local probes during the enabled walk.

| ORE | Off | On | MiB off | MiB on | Replay overlap |
| --- | ---: | ---: | ---: | ---: | ---: |
| 1066 | 8,760 | 1,935 | 693 | 1,218 | — |
| 11196 | 16,964 | 15,311 | 1,040 | 1,600 | 2,469/2,768 |
| 11553 | 20,811 | 18,973 | 700 | 1,126 | 1,904/2,864 |
| 15695 | 18,625 | 17,930 | 6,130 | 6,145 | — |

Timeout totals fell from 65,160 to 54,149 in the repeat and from
75,606 to 63,895 in the first run. Counts depend on walk order and
deadline. Both runs preserved the named closure, empty classes and
consistency status on all four. All remained incomplete, with consistency
undetermined on 15695. Neither target gained full-source hierarchy links.

The repeat matched on 181/181 broader inputs at 3 s and 23/24 stress
inputs at 5 s. Both arms completed on 153 and 17 respectively. HermiT
confirmed the three additional links on 10019. The first run matched
180/181 and 23/24. HermiT confirmed all 121 links missing on 7361
and both additions on 10019. Both arms agreed on both inputs at 15 s
and recovered the affected links, though classifications remained
incomplete. Separate HermiT checks confirmed 112 trusted refutations
each on 5260 and 7712. Keep both switches opt-in given the memory
cost and deadline sensitivity.

### Two-size large probe follow-up

Compared with c6da71d3, both arms enabled inverse chains and large
probes with the same single-thread settings and 100 s deadline.
The first comparison ran all four inputs concurrently. The repeat
ran the two targets concurrently. Processes shared the host with
other tests. The table counts distinct LOCAL exclusions on the fixed
manifests, all class-pair timeout markers, and peak RSS in MiB.
Each column shows the previous schedule followed by the new one.

| Run | ORE | Fixed pairs | Timeout markers | Peak MiB |
| --- | --- | ---: | ---: | ---: |
| First | 1066 | — | 1,982 → 2,036 | 1,097 → 1,132 |
| First | 11196 | 2,358 → 2,392 | 14,641 → 14,685 | 1,602 → 1,557 |
| First | 11553 | 1,527 → 2,191 | 19,090 → 18,649 | 1,126 → 1,190 |
| First | 15695 | — | 15,503 → 15,465 | 6,129 → 6,137 |
| Repeat | 11196 | 2,375 → 2,519 | 15,101 → 14,957 | 1,582 → 1,585 |
| Repeat | 11553 | 2,185 → 2,491 | 18,810 → 18,635 | 1,166 → 1,185 |

The repeat gained 457 local exclusions and lost seven. Fewer retained
solver slots did not consistently lower peak RSS. The full-source
replay verified all 5,632 in 157 s. Cached rows accounted for 634,
small probes for 1,154, large probes for 3,084 and extended retries
for 760. The four saturation reductions still passed.

Both matched runs preserved named closure, empty classes and consistency
status. All matched classifications remained incomplete. Both schedules
agreed on all 181 broader inputs at 3 s and all 24 stress inputs at 5 s.
Both completed on 153 and 17 respectively. Follow-up comparisons on 7361
and 10019 also agreed at 15 s and remained incomplete.

### Compact atom storage and shared restrictions

Compared with ba45b158, finite solvers now allocate a contiguous page
per used predicate and arity. Unary cells and role edges never alias.
Only referenced cells get SAT variables. The decoder skips unallocated
cells. Short clauses share a scratch buffer. Compact encoding reuses
a named existential's full definition across axioms in the same solver,
keyed by role, filler and subject. Nested filler values are shared only
within the current immutable axiom. Root literals and exclusions remain
per-call assumptions. Original-source verification remains mandatory.

The fixed [residual replay](../scripts/ore-modules/README.md#fixed-622-pair-replay)
uses 42 roots. Seven account for 546 of 622 pairs. Cold construction
across those seven roots gave the following totals. Atom bytes estimate
table capacity alone. The old estimate uses hash capacity times entry
size. The new estimate uses allocated offset and literal vector capacity.
Neither includes SAT storage or the separate definition caches.

| Domain | Clauses before → after | Construction before → after (ms) | Atom bytes before → after |
| --- | ---: | ---: | ---: |
| 8 | 3,094,912 → 1,895,752 | 214.7 → 79.1–102.5 | 6,422,528 → 3,244,032 |
| 12 | 7,337,716 → 4,324,096 | 505.8 → 169.7–209.2 | 12,845,056 → 3,702,784 |

One previous-build run resolved 75/622 with bounded rows. The new
build resolved 513, 160 and 445 across three runs with varying host
load. The independent full replay verified all 5,632 in 73.87 s.
Cache reuse accounted for 580 pairs, small probes 1,229, large probes
3,557 and extended retries 266. The prior run took 157 s with 760
extended retries. Neither replay uses the live walk order.

The 100 s matched runs used the preceding flags with both switches
enabled on both builds. Each process used one Rayon thread. The first
comparison ran the four inputs concurrently. The repeat ran two at a
time on the shared host. Local coverage counts trace hits across the
fixed 5,632 pairs. The residual column restricts those hits to the
622 absent from the previous experiment. The comparison build can
itself recover some on a new run.

| Run | ORE | Local coverage | Residual | Timeout markers | Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| First | 1066 | — | — | 2,334 → 3,356 | 1,097 → 809 |
| First | 11196 | 2,405 → 2,486 | 19 → 24 | 15,533 → 14,455 | 1,546 → 1,252 |
| First | 11553 | 2,040 → 2,677 | 3 → 259 | 18,823 → 18,456 | 1,152 → 915 |
| First | 15695 | — | — | 30,778 → 22,842 | 6,141 → 6,136 |
| Repeat | 11196 | 2,353 → 2,481 | 21 → 17 | 16,076 → 14,289 | 1,513 → 1,227 |
| Repeat | 11553 | 2,188 → 2,700 | 2 → 280 | 18,710 → 18,442 | 1,115 → 911 |
| Repeat | 1066 | — | — | 1,615 → 3,720 | 1,131 → 813 |
| Repeat | 15695 | — | — | 13,979 → 10,978 | 6,142 → 6,140 |

Both comparisons preserved the named closure, empty classes and
consistency status. All four were incomplete, with consistency
undetermined on 15695. On 1066 the walk itself recorded fewer timeout
markers (2,332 → 1,329 and 1,597 → 1,137). It finished with no
unvisited roots and left 23.4 and 30.0 seconds for subsequent sweeps,
which raised the total. On 11196 the repeat lost four residual hits
despite improving overall coverage. Most gains came from 11553.

The 3 s broader comparison matched on 180/181 and the 5 s stress
comparison on 24/24. Both arms finished on 153 and 17 respectively.
The change on 7361 consisted of 890 additional named subsumptions.
Both builds recovered all of them at 15 s and remained incomplete.
A separate HermiT audit confirmed the 90 and 95 distinct trusted
refutations logged on 5260 and 7712 across the 3 s and 15 s runs.
HermiT independently confirmed all 890 additions on 7361.

### Dense 11196 rows and query ordering

The 8-element solver can grow through reuse. If its encoding contains
at least 150,000 clauses, limit its remaining solve time to what is left
of 40 ms from the start of this attempt. Encoding may already have used
that much. Try fresh 12-element solvers in two orders, giving the first
up to 260 ms and the second the remaining row allowance. All attempts
share the original global and per-row limits. Smaller encodings retain
the previous schedule. These cutoffs are empirical.

One solver orders non-root elements by a descending lexicographic
comparison over at most 64 class labels. It starts with the queried
class and follows positive named inclusions, intersections and existential
fillers in source order after canonical sorting. The other solver uses
ordinary search. Direct existential requirements sharing a role select
ordered search first. No ontology or class identifiers drive this choice.
Both solvers start with a fresh variable order and neither is pooled.
Ordering can exclude valid assignments, especially if an assertion pins
element 1. Only a verified model counts. Failure cannot establish a
positive link. An exhaustive two-label test checks all 64 interpretations
on three elements, including both values of each root label.

Compared with 9bf91efc, two paired repetitions of the
[direct replay](../scripts/ore-modules/README.md#query-order-and-deadline-check)
alternated which build ran first. Each root had four trials per budget.
Counts below require verification of the entire row.

| Root | Pairs | Previous 300 / 350 / 400 ms | Revised 300 / 350 / 400 ms | Revised elapsed |
| --- | ---: | --- | --- | --- |
| UBERON_0001999 | 106 | 0 / 0 / 0 | 4 / 4 / 4 | 143–167 ms |
| UBERON_0010956 | 95 | 1 / 1 / 4 | 4 / 4 / 4 | 236–290 ms |

Load still matters. Three separate 622-pair replays during concurrent
work each verified 526 within row budgets, leaving UBERON_0010956 and
one other pair open. Two full replays verified all 5,632, including the
201 targeted pairs within the normal budgets. Extended retries accounted
for 531 and 62 pairs, with total runtimes of 53.12 and 20.37 seconds.

Both 100 s matched comparisons recovered all 201 targeted non-subsumptions
in the live walk, up from 95 in each baseline run. The two builds used
the preceding finite walk flags, including large probes, and one Rayon
thread per process. Four inputs ran concurrently in the first comparison
and two in the repeat. Processes shared the host with other work.

| Run | ORE | Fixed local exclusions | Timeout markers | Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| First | 1066 | — | 2,606 → 2,400 | 806 → 1,053 |
| First | 11196 | 2,589 → 2,696 | 14,056 → 14,166 | 1,205 → 1,337 |
| First | 11553 | 2,790 → 2,792 | 18,527 → 18,706 | 942 → 1,073 |
| First | 15695 | — | 24,546 → 23,380 | 6,140 → 6,147 |
| Repeat | 11196 | 2,583 → 2,689 | 14,520 → 14,558 | 1,292 → 1,435 |
| Repeat | 11553 | 2,799 → 2,795 | 18,623 → 18,777 | 954 → 1,119 |

Coverage on the 622-pair subset rose from 487 to 595 and from 488 to
594. The additional construction cost raised peak memory and both target
timeout counts. All named closures, empty classes and consistency statuses
agreed. Classifications remained incomplete. Keep large probes opt-in.

The 3 s broader comparison matched on 180/181, with both builds finished
on 153. All 24 stress inputs matched at 5 s, with both finished on 17.
On 7361 both builds exhausted the deadline during preparation before any
finite probe. The new run lacked 3,221 closure links at 3 s. Both recovered
all of them at 15 s, still incomplete. HermiT independently confirmed
all 3,221 links. HermiT also confirmed 108 distinct
trusted refutations on 5260 and 104 on 7712 in the separate audit.

### Independent SAT memory and remaining walk pairs

Against 6666bce, dense probes now discard the size-8 state and release
idle size-4, size-6 and size-12 solvers before building the independent
size-12 searches. Active leases are unaffected. Private solvers shed
construction caches before solving. The first size-12 attempt can use
350 ms within the original 400 ms group budget. Ordering goes first
when at least a quarter of direct existential restrictions repeat a role.
Otherwise plain search goes first.

With large probes enabled, each root can make a further private
attempt to exclude the first surviving candidate. This costs up to
260 ms at size 11 in addition to the group budgets. A verified row
permits one distinct follow-up at size 12 for up to 200 ms. The global
deadline bounds both.
Failure is inconclusive. Only checked models contribute exclusions.
This remains experimental and opt-in.

The prior walks missed 144 and 148 pairs in LOCAL, with 138 in common.
Three full-source replays of the 154 distinct pairs verified all 154
each time without the verification index. Both builds also verified
all 24 dense rows across two rounds, both orders and 300/350/400 ms.

On 11553 an earlier size-10 retry left UBERON_0010312 against
UBERON_0000061 open in both runs. In isolation that query timed out
at 260 ms on size 10 and verified at sizes 11 and 12 in 184 and 88 ms.
The scheduler uses no ontology identifiers.

All four reduced positive and bottom examples still required the
inverse-chain switch. The separate replay verified all 5,632 pairs in
15.07 s, including one extended retry on 11196.

The 100 s matched runs used the preceding flags and one Rayon thread
per process. For 11196 and 11553 both builds also emitted final
verified label intersections (baseline plus the same reporting code).
LOCAL counts explicit walk exclusions among the original 5,632.
Evidence includes checked rows from other phases, even if a timeout
had already been recorded. Neither measure establishes completeness.

| Run | ORE | LOCAL | Evidence | Timeout markers | Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: | ---: |
| First | 1066 | — | — | 4,477 → 1,141 | 1,019 → 1,005 |
| First | 11196 | 2,679 → 2,699 | 2,747 → 2,764 | 14,296 → 13,791 | 1,449 → 1,352 |
| First | 11553 | 2,793 → 2,862 | 2,794 → 2,862 | 18,704 → 18,158 | 1,084 → 1,042 |
| First | 15695 | — | — | 12,533 → 13,218 | 6,153 → 6,141 |
| Repeat | 11196 | 2,687 → 2,702 | 2,758 → 2,768 | 14,516 → 13,890 | 1,372 → 1,362 |
| Repeat | 11553 | 2,793 → 2,863 | 2,794 → 2,863 | 18,777 → 18,005 | 1,063 → 1,069 |

Both comparisons preserved the 201 difficult exclusions in LOCAL.
The first covered 154/154 prior gaps with evidence (89 LOCAL), the
repeat 153/154 (87 LOCAL). Both covered the full 622-pair subset with
evidence. The first left four other pairs on UBERON_0013127 and two
on UBERON_0000124 without evidence. The latter two had baseline evidence.
All six were covered in the repeat, which instead missed UBERON_0011288
against UBERON_0000479 on 11553. The separate replay checked that pair.
Named closures, empty classes and consistency statuses matched throughout
the 100 s runs. All remained incomplete. Peak RSS varied with load and
rose slightly on 11553 in the repeat. Timeout markers rose on 15695.

At 3 s the broader comparison matched on 180/181, with both builds
finished on 153. At 5 s the stress comparison matched on 23/24, with
both finished on 17. On 7361 both exhausted the deadline in preparation.
The new runs omitted 723 links on 7361 and two on 10019. Neither input
made a finite SAT attempt. HermiT confirmed all 725 links. Both builds
recovered every link and agreed with a 15 s budget, still incomplete.
The separate 3 s and 15 s trust audit confirmed all 111 distinct
refutations on 5260 and all 111 on 7712 with HermiT.

Three additional alternating process pairs running replay_dense_roots
alone had essentially unchanged median peak RSS (259.44 → 259.42 MiB
from wait4). This test starts without the preceding walk's pooled small
solvers. Both builds checked all 36 rows in these measurements. The
full-run reductions therefore do not establish lower standalone peak
memory for an isolated dense search.

### Repeated recovery and allocation costs

The 11553 miss at d4391b7 was UBERON_0011288 against UBERON_0000479.
In a fresh solver a four-element witness took about 4 ms. A walk can
consume both focused attempts before reaching that candidate. After
the two original attempts the walk now permits up to three later
candidates to use a private size-4 search for at most 20 ms each.
Each candidate consumes at most one slot. Later attempts require a
verified row. The original ontology checker remains mandatory.

An intermediate run under contention missed all 61 UBERON_0009865
exclusions in both builds. A root with no existing row receiving the
full 400 ms group budget now gets an additional 200 ms, available to
the first independent search. The 300/350/400 ms direct probe tests
retain their original limits. The global deadline bounds all attempts.
There are no ontology identifiers in the scheduling logic.

The CLI feature `compact-allocator` selects mimalloc for the process.
Musl already used it. Other default builds retain their system
allocator. The reasoner feature `mimalloc-tests` selects it only
inside the unit-test binary. This changes allocation and reuse of
memory across independent searches without changing SAT variables,
clauses or model checks. See the module README for reproduction.

The 100 s comparisons below use d4391b7 as baseline, one Rayon thread
per process and the previous opt-in walk and evidence settings. The
first run used four concurrent input pairs. The repeat used the two
targets in reverse launch order. The control compares the revised
system allocator build with the same revision using mimalloc.
Processes shared the host with other jobs. RSS is the process peak.

| Run | ORE | Verified evidence | Timeout markers | Peak RSS (MiB) |
| --- | --- | ---: | ---: | ---: |
| First | 1066 | — | 493 → 533 | 1,007 → 413 |
| First | 11196 | 2,768 → 2,768 | 13,836 → 13,712 | 1,388 → 644 |
| First | 11553 | 2,800 → 2,862 | 18,295 → 18,064 | 1,050 → 424 |
| First | 15695 | — | 24,762 → 15,017 | 6,137 → 4,590 |
| Repeat | 11196 | 2,768 → 2,768 | 13,894 → 13,700 | 1,415 → 645 |
| Repeat | 11553 | 2,862 → 2,862 | 18,215 → 18,066 | 1,042 → 415 |
| Control | 11196 | 2,768 → 2,768 | 13,780 → 13,716 | 1,320 → 644 |
| Control | 11553 | 2,864 → 2,864 | 18,042 → 18,033 | 995 → 412 |

The intersection across all three mimalloc runs included all 154 gaps
(82 and 72), also covered by the revised system build in the control.
The original baseline covered 92 in the first run and 154 in the repeat.
Explicit LOCAL hits on these gaps were 97, 96 and 88 in the revised
mimalloc traces. The remainder had verified evidence in other rows.
Both dense roots retained all 201 LOCAL exclusions in every comparison.
The first two runs lacked evidence for two other pairs on UBERON_0000124.
All named closures, empty classes and consistency statuses matched.
All 100 s classifications remained incomplete. The timeout marker
count on 1066 increased by 40 in the first run.

The separate gap replay, which retains the original 400 ms group cap
and one focused attempt, covered 154, 154 and 153 during concurrent
build and benchmark activity. UBERON_2001950 against Status missed once.
Five more replays after the matched classifications all covered 154.
The full 5,632-pair replay verified every pair in 62.31 s under load
and in 12.22 s after classification, with 121 and one extended retries
respectively. Wall-clock coverage can still vary with host load.

Standalone dense probes ran as three alternating process pairs on
macOS for each comparison. Median peak RSS fell from 259.14 MiB at
d4391b7 to 111.81 MiB (56.9%). The same-revision allocator control
measured 260.23 versus 111.81 MiB. Every process verified 12/12 rows
in both orders across 300, 350 and 400 ms limits. This reduction
depends on selecting the allocator, which applies to the whole process.

The 3 s ORE comparison matched 180/181, with both builds finished on
153. All 24 stress inputs matched at 5 s, with 17 finished on both.
Both builds exhausted the 3 s budget on 7361 during preparation before
any finite search. The revised build reported 4,664 additional links.
Both recovered every one and agreed at 15 s, still incomplete.
HermiT independently confirmed all 4,664 links. It also confirmed
all 109 and 110 distinct trusted refutations on
5260 and 7712 respectively in the separate 3 s and 15 s audit.

### Dense roots under contention and shorter deadlines

Compared with 0615456, a dense defined root with no live exclusions
and no ordering preference now tries a fresh domain of 11 before 12.
With finite cover, local and large probes and the finite walk enabled,
the timed classifier reserves 44% for hierarchy work, up from 40%.
A class with no label verdict can use a cached witness or a size-four
search capped at 4 ms before tableau. If grouped and first focused
searches produced no model, the walk can try one root-only portfolio
of private domains 9, 10, 13 and 12 within the global deadline.
Failure is cached for that walk only. Only checked models supply
exclusions. The first 100 s run verified 217/3,403 class searches
and 2/2 root retries on 11196, and 104/3,081 and 3/4 on 11553.

Both release binaries used the compact allocator and one Rayon thread
per process with the same finite, local, positive and inverse-chain
settings. The first run launched all eight processes together. The
repeat reversed launch order for the two targets. The 60 s runs
overlapped other benchmark work. Counts compare baseline to candidate.
Pair timeouts count individual hierarchy probes. All markers include
class checks and roots the walk never reached.

| Seconds | ORE | Pair timeouts | All markers | Peak MiB |
|---|---|---:|---:|---:|
| 100 | 1066 | 161 → 157 | 2,082 → 3,184 | 414 → 410 |
| 100 | 11196 | 944 → 231 | 13,743 → 12,735 | 643 → 644 |
| 100 | 11553 | 259 → 60 | 18,060 → 17,679 | 417 → 413 |
| 100 | 15695 | 14 → 16 | 12,435 → 12,437 | 4,607 → 4,604 |
| 100 repeat | 11196 | 907 → 225 | 13,714 → 12,862 | 648 → 645 |
| 100 repeat | 11553 | 268 → 70 | 18,061 → 17,767 | 424 → 423 |
| 60 | 11196 | 18 → 28 | 15,707 → 15,634 | 643 → 645 |
| 60 | 11553 | 9 → 29 | 18,194 → 18,189 | 417 → 406 |

Every matched run agreed on named closure, empty classes and consistency
status. All remained incomplete. Both builds covered the 154 fixed
pairs in the first run. Candidate evidence covered 154/154 in all three
runs. The shorter walk reached 42 more roots across the two sources
but recorded 30 more individual timeouts. Unvisited roots still dominate.
The additional 1,102 markers on 1066 warrant attention.

The separate full-source module replay verified all 5,632 pairs in
10.15 s without extended retries. All four reduced examples passed
their switch controls. Three ordinary gap replays covered 154/154.
Three alternating isolated dense measurements verified all 12 trials
per process with median peak RSS of 111.81 versus 111.75 MiB.

With fixed 100/300/180 ms slices and 12 concurrent processes split
between builds, 18/18 candidate and 0/18 baseline processes completed
both root orders. With eight other benchmarks running concurrently,
only 2/12 candidate processes completed. At 20 candidate processes
alone, 0/40 completed. Every failure in that control left one pair
open at UBERON_2001950. Letting the large search spend unused local
and focus time within the same 580 ms row allowance gave 100/100
complete processes across five rounds of 20. This pooled schedule is
a replay experiment. The production walk already allows up to 600 ms
for a full-budget large search without a witness and has separate
fallbacks. The replay excludes those extra rescue attempts.

At 3 s the broader ORE comparison agreed on 180/181 inputs, with
153 finished on both. At 5 s the stress set agreed on 23/24 with
17 finished on both. The candidate added 11,286 links on 7361 during
a preparation timeout and omitted two on 10019. Neither difference
involved a finite search. At 15 s both builds agreed and recovered
all disputed links, still incomplete. HermiT independently confirmed
all 11,288 subsumptions. In the separate trusted-refutation audit,
HermiT confirmed satisfiability for 109/109 on 5260 and 110/110 on 7712.

### Reaching more hierarchy roots under a deadline

The comparison baseline is 84765f0. Both arms use the compact release
allocator, a single Rayon worker per process and the same finite walk,
local and large probes, verification index and positive inference settings
as above. An unvisited root is a placement the walk could not start.
A pair timeout is an individual walk probe. Total markers also include
class probes, interrupted frontiers and later sweeps. These counts vary
with the amount of work reached before the deadline.

When the large walk has already incurred cuts before placement, the
grouping pass now starts with classes that have a verified model.
It retries failed groups with few remaining candidates first, using
the local solver for up to 10 ms. Classes without a model then get
their own pass and retries. The overall grouping share stays at 40%
of the remaining walk budget. Class placement retains tier boundaries.

Focused searches still share five slots per root. In constrained walks,
a failed exclusion can use the next slot even when some other model
exists. The portfolio tries domains 11, 12, 10, 13 and 4 with respective
caps of 550, 420, 290, 240 and 20 ms, always bounded by the global
deadline. During profiling, a size-12 witness for the exclusion of
UBERON_0000061 from UBERON_0010312 took 182 ms, close to the prior
200 ms cap. A size-10 witness for UBERON_2001749 against UBERON_0004458
took 185 ms. The scheduler uses no ontology or class identifiers.

The walk now refreshes checked finite rows before the final sweeps.
The defined-superclass pass filters verified exclusions before allocating
per-pair statistics, preserving explicit verification mode. When time
remains, the same-tier pass groups candidates by root and tries the
largest groups first within half its remaining time. It removes pairs
only on checked evidence. All other pairs retain the ordinary fallback.
The timing log reports SWEEP_REFRESH and, when reached, SWEEP_GROUPS.

The first 100 s run launched all four matched pairs together. The
repeat reversed the two target inputs and overlapped the 60 s runs
and the six-worker broader evaluation. Each table entry compares
baseline to candidate. Peak memory is process RSS in MiB.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
|---|---|---:|---:|---:|---:|
| 100 s | 1066 | 0 → 0 | 143 → 147 | 3,318 → 761 | 445 → 413 |
| 100 s | 11196 | 9,283 → 8,462 | 211 → 152 | 12,707 → 11,839 | 644 → 645 |
| 100 s | 11553 | 8,961 → 8,767 | 58 → 36 | 17,693 → 17,480 | 422 → 424 |
| 100 s | 15695 | 11,819 → 12,095 | 6 → 2 | 11,831 → 12,102 | 4,604 → 4,558 |
| 100 s repeat | 11196 | 9,289 → 8,481 | 197 → 152 | 12,708 → 11,859 | 645 → 645 |
| 100 s repeat | 11553 | 8,966 → 8,767 | 96 → 36 | 17,741 → 17,481 | 423 → 426 |
| 60 s | 11196 | 9,591 → 9,405 | 59 → 23 | 14,863 → 14,646 | 643 → 644 |
| 60 s | 11553 | 8,997 → 8,881 | 13 → 4 | 18,031 → 17,915 | 406 → 420 |
| 60 s repeat | 11196 | 9,523 → 9,212 | 55 → 23 | 13,810 → 13,476 | 644 → 645 |
| 60 s repeat | 11553 | 8,997 → 8,841 | 12 → 4 | 17,957 → 17,793 | 422 → 414 |
| 100 s repeat | 1066 | 0 → 0 | 106 → 121 | 3,775 → 682 | 414 → 413 |

The second 60 s comparison reversed launch order and overlapped the
1066 repeat. The final candidate covered all 154 exclusions with
verified evidence in each of the four target comparisons. An earlier
pilot with a 300 ms first focused attempt missed UBERON_2001950
against Status in a loaded repeat. The tests establish observed
coverage under these schedules, without a wall-clock guarantee.

Every matched comparison agreed on named closure, empty classes and
consistency status. All remained incomplete. 1066 finished in 93.59
and 82.09 seconds compared with 100.14 and 100.10 seconds. Its walk
had slightly more individual timeouts. Its same-tier groups eliminated
2,766/2,779 and 2,722/2,726 candidate pairs in 454 and 333 ms.
On 15695 the single matched run reached 276 fewer roots and logged
271 more markers. The two targets still have thousands of unvisited
roots even after the improvements.

The full-source module replay verified 5,632/5,632 in 13.91 seconds,
including 95 extended retries. All four reduced examples passed
their switch controls. The release reasoner, saturation and core
library suites passed 458, 129 and 445 tests respectively.

At 3 s the broader comparison agreed on 180/181, with 153 finished
on each side. Both builds timed out during preparation on 7361 before
any finite search. HermiT confirmed all 151 links added by the candidate.
Both agreed at 15 s and remained incomplete. At 5 s all 24 stress
inputs agreed on the results compared, with 17 baseline and 21 candidate
runs finished. HermiT confirmed all 111 and 112 distinct trusted
refutations in the separate audits of 5260 and 7712.
On 1066 the candidate reached more trusted checks. HermiT verified
980/980 and 962/962 distinct candidate refutations, including 972
and 952 absent from the respective baseline traces.

### Reducing unvisited roots after b211a7c

The finite search iterates set bits in source order when collecting
active axioms. Model decoding visits only allocated names, keeping
class and role pages separate. The source records individuals from
class assertions once. Inverse-role saturation memoizes applicable
self-loop chain heads per role within each frozen scan. It still checks
each root independently before adding a fact.

In a timed large walk, the grouping budget is now 65% of the remaining
walk time if more than three quarters of label rows have verified finite
models. Otherwise it is 48% after pre-walk cuts and 40% without them.
Unused time flows forward. A failed parent group without a cached model
can retry with six elements for up to 30 ms. The verifier still checks
the original axioms. No search failure counts as an entailment.

In a contended pilot, one failed root (UBERON_0009865) left 61 priority
pairs unresolved. A separate probe found a verified size-14 model in
172 ms. The private root rescue now includes a size-14 attempt capped
at 400 ms after sizes 9 and 10. The global deadline still applies.
No scheduling decision uses the source name or a class identifier.

The comparison uses b211a7c as baseline with the same compact allocator,
finite walk and inference settings, one Rayon worker per process and
identical input hashes within each pair. The initial four matched pairs
ran concurrently. The target repeats and the first short comparison
overlapped the broader evaluation. The other two repeats overlapped
the second short comparison. Counts compare baseline to candidate.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
|---|---|---:|---:|---:|---:|
| 100 s | 1066 | 0 → 0 | 145 → 145 | 769 → 779 | 434 → 419 |
| 100 s | 11196 | 8,353 → 8,096 | 152 → 136 | 11,713 → 11,438 | 644 → 634 |
| 100 s | 11553 | 8,760 → 8,597 | 33 → 37 | 17,472 → 17,306 | 421 → 420 |
| 100 s | 15695 | 10,964 → 8,155 | 5 → 2 | 10,974 → 8,160 | 4,564 → 4,530 |

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
|---|---|---:|---:|---:|---:|
| 100 s | 1066 | 0 → 0 | 145 → 145 | 769 → 779 | 434 → 419 |
| 100 s | 11196 | 8,353 → 8,096 | 152 → 136 | 11,713 → 11,438 | 644 → 634 |
| 100 s | 11553 | 8,760 → 8,597 | 33 → 37 | 17,472 → 17,306 | 421 → 420 |
| 100 s | 15695 | 10,964 → 8,155 | 5 → 2 | 10,974 → 8,160 | 4,564 → 4,530 |
| 100 s repeat | 11196 | 8,532 → 8,271 | 162 → 135 | 11,912 → 11,621 | 645 → 647 |
| 100 s repeat | 11553 | 8,783 → 8,611 | 54 → 49 | 17,517 → 17,342 | 418 → 406 |
| 60 s | 11196 | 9,384 → 9,127 | 23 → 23 | 14,131 → 13,778 | 646 → 647 |
| 60 s | 11553 | 8,878 → 8,863 | 4 → 4 | 17,869 → 17,847 | 407 → 414 |
| 60 s repeat | 11196 | 9,282 → 9,075 | 54 → 32 | 13,789 → 13,462 | 645 → 647 |
| 60 s repeat | 11553 | 8,863 → 8,830 | 22 → 9 | 17,867 → 17,808 | 416 → 427 |
| 100 s repeat | 1066 | 0 → 0 | 138 → 118 | 760 → 726 | 411 → 419 |
| 100 s repeat | 15695 | 9,294 → 6,537 | 1 → 1 | 9,299 → 6,543 | 4,590 → 4,569 |

All matched runs agreed on named closure, empty classes and consistency
status. They remained incomplete. All four candidate runs on the target
pair of ontologies covered 82/82 and 72/72 priority exclusions. This is
observed coverage under the tested schedules. The first run added ten
markers on 1066 and four individual timeouts on 11553. Neither increase
recurred. The shorter runs reached only 15 and 33 additional roots on
11553.

On 15695 the first run reduced decoding from 5.02 to 1.06 seconds
across 38,485 and 42,411 calls respectively. Axiom selection took
5.65 and 6.01 seconds for 44,512 and 55,229 calls. Label construction
fell from 21.18 to 17.64 seconds. The grouping pass verified 15,382
rows compared with 10,771. Preparation still consumed 40.36 seconds
before label construction.

The release suites passed 461 reasoner, 129 saturation and 445 core
library tests. The indexed selection matched the scan on 512 sampled
roots of 15695. The indexed verifier comparison, all four reduced
examples and all 67 inverse-path conclusions passed. The separate
full-source replay verified 5,632/5,632 pairs in 13.75 seconds,
including 95 extended retries.

At 3 s the broader set agreed on 180/181 inputs, with 153 finished on
both sides. On 7361 the candidate added 194 links during a preparation
timeout. At 5 s the stress set agreed on 23/24, with 21 finished on
both sides. On 10019 the candidate added two links and lost one.
Neither difference involved a finite attempt. HermiT confirmed all
197 disputed links. Both builds recovered them and agreed at 15 s,
still incomplete. HermiT also verified all 961 distinct candidate
refutations in each 1066 run and 111/111 and 110/110 distinct
refutations in the separate 5260 and 7712 audits.

### Preparation and hierarchy coverage after ef1122f

Fact processing now caches ascending snapshots of short rows in both
directions of the class hierarchy. A new subsumption invalidates the
source's superclass row and the target's subclass row together. Only
initial dense matrices of 4,096 to 50,000 rows qualify. Rows longer
than 128 entries and later synthetic classes bypass the cache.
The regression test populates both caches before inserting an edge
and then grows a row past the cap.

Chain propagation snapshots the length of each append-only fact list
and reads its original prefix in order. The fact set and witness maps
use hashbrown. Exported facts still sort by subject, role and target.
Within a frozen witness scan, the incoming role can rule out both
orientations of a chain join before scanning the root's outgoing
edges. Direct inverse triggers still fire independently.

The opt-in timed large-model walk can now use 49% of the post-preparation
budget, up from 44%. The label cutoff remains at 45%. With verified
finite models for over three quarters of the classes, grouped checks
can spend 72% of the remaining walk. Otherwise, after pre-walk cuts,
they may use up to two thirds while reserving half the walk or 15 s,
whichever is smaller, for individual probes. The other cases retain
the 40% grouping budget. All cutoffs govern search only.

The matched comparison uses ef1122f and the same release settings,
input hashes and concurrent schedule as the previous table. Each
process used one Rayon worker. Counts run from baseline to candidate.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 136 → 137 | 748 → 751 | 443 → 419 |
| 100 s | 11196 | 7,909 → 7,332 | 152 → 77 | 11,240 → 10,595 | 647 → 655 |
| 100 s | 11553 | 8,598 → 8,451 | 34 → 17 | 17,264 → 17,135 | 416 → 427 |
| 100 s | 15695 | 6,560 → 4,917 | 1 → 1 | 6,565 → 4,923 | 4,530 → 4,570 |
| 100 s repeat | 11196 | 8,227 → 7,554 | 135 → 54 | 11,598 → 10,830 | 647 → 655 |
| 100 s repeat | 11553 | 8,598 → 8,475 | 48 → 22 | 17,330 → 17,204 | 424 → 444 |
| 60 s | 11196 | 9,206 → 8,902 | 34 → 32 | 13,523 → 12,814 | 633 → 654 |
| 60 s | 11553 | 8,873 → 8,782 | 4 → 4 | 17,842 → 17,726 | 408 → 428 |
| 60 s repeat | 11196 | 9,085 → 8,835 | 32 → 54 | 13,478 → 12,804 | 647 → 657 |
| 60 s repeat | 11553 | 8,844 → 8,773 | 6 → 22 | 17,821 → 17,741 | 418 → 437 |
| 100 s repeat | 1066 | 0 → 0 | 134 → 133 | 733 → 756 | 420 → 420 |
| 100 s repeat | 15695 | 6,754 → 4,904 | 6 → 1 | 6,764 → 4,910 | 4,530 → 4,579 |

Each of the four target comparisons retained all 82 exclusions on
11196 and all 72 on 11553, checked against the fixed manifests using
local refutations and verified finite rows. In fact, the two candidate
traces together covered all 5,632 module pairs in each comparison.
The separate full-source replay also verified all 5,632 in 13.40 s,
including 95 extended retries. All matched classifications agreed on
named closure, empty classes and consistency status and remained
incomplete.

Both targets had fewer unvisited roots and fewer total timeout markers
in every comparison. The second 60 s run had more individual pair
timeouts on both targets. Peak RSS increased by 8 to 21 MiB on the
two targets. On 1066 both runs visited every root.

The release library suites passed 461 reasoner, 130 saturation and 445
core tests. The seven inverse-path reductions, 67 original conclusions,
four module controls and indexed verifier comparison passed. Indexed
axiom selection matched a full scan for 512 roots on 15695.

At 3 s the broader set agreed on 179/181 inputs, including all 153
that finished on both sides. During preparation timeouts the candidate
added 71 links on 11695 and 1,412 on 7361. At 5 s the stress set
agreed on 23/24 inputs, including all 21 that finished on both sides.
The candidate missed one link on 10019. None of the three differences
involved a finite attempt. At 15 s both builds recovered every disputed
link and agreed on all three inputs, still incomplete.

On 15695, time before label construction fell from 37.95 to 26.70 s
and from 40.76 to 28.16 s on repeat. Saturation fell from 32.83 to
21.67 s and from 35.13 to 22.61 s. The two witness scans within
saturation took 10.94 versus 7.96 s and 11.78 versus 8.45 s.
All four traces recorded 2,555,890 initial facts. The precheck still
cost 4.87 and 5.36 s in the candidate. Peak RSS rose by 40 and 49 MiB.
On 1066 the candidate recorded 3 and 23 additional timeout markers.

HermiT confirmed all 1,484 disputed links, including the link missed
by the candidate on 10019. It also confirmed all 962 distinct trusted
refutations in each candidate run on 1066, and all 112 on 5260 and
109 on 7712 in the separate 3 s and 15 s audits.

### Adaptive saturation rows and bounded retries after ec2e4cc

The closure and its transpose, plus the two matrices used to deduplicate
queued pairs, now choose storage per row for initial universes of 8,193
through 50,000 class IDs. Short rows hold up to 128 sorted IDs. Inserting
the 129th distinct ID promotes that row to a bitset. Smaller universes
still use dense matrices and larger ones use sparse sets. All paths
enumerate IDs in ascending order. The transitivity filter uses bitwise
subtraction when every participating row is a bitset. A regression test
compares promotion, duplicates, growth and subtraction with dense rows.

Binary conjunctions in the finite encoder reuse the clause buffer.
The literal order, constant folding and variable order match the general
conjunction encoder. The two lookup tables for fillers and existential
definitions use hashbrown.

When the timed large walk has pre-walk cuts and at most three quarters
of its rows have finite witnesses, grouped queries reserve two fifths
of the walk or 12 seconds, whichever is less, for individual probes.
They spend at most three quarters of the walk. After five focused
searches on a difficult root with a witness, the extended walk can
make one fresh size-11 attempt on the remaining candidates, with
a 330 ms solve budget and the global deadline. Only exclusions from
a checked model count. A disjunction test checks that relaxing the
group leaves entailed labels intact and the private solver is discarded.

The table compares ec2e4cc with this change. As above, each matched
pair used the same input hash, release flags and one Rayon worker per
process. The first four comparisons ran together. The target repeats
and first short runs overlapped the broader evaluation. The other
repeats overlapped the second short runs.
Two additional short comparisons ran with no broader evaluation in
progress, reversing target order in the last one.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 134 → 134 | 748 → 743 | 428 → 335 |
| 100 s | 11196 | 7,407 → 7,233 | 77 → 23 | 10,701 → 10,475 | 656 → 365 |
| 100 s | 11553 | 8,447 → 8,432 | 27 → 1 | 17,186 → 17,129 | 432 → 297 |
| 100 s | 15695 | 5,499 → 5,075 | 1 → 1 | 5,505 → 5,081 | 4,579 → 3,815 |
| 100 s repeat | 11196 | 7,583 → 7,423 | 58 → 32 | 10,895 → 10,681 | 655 → 393 |
| 100 s repeat | 11553 | 8,461 → 8,452 | 22 → 1 | 17,204 → 17,151 | 411 → 335 |
| 60 s | 11196 | 8,895 → 8,639 | 54 → 1 | 13,069 → 12,379 | 656 → 364 |
| 60 s | 11553 | 8,778 → 8,683 | 4 → 1 | 17,738 → 17,626 | 414 → 321 |
| 60 s repeat | 11196 | 8,867 → 8,594 | 23 → 32 | 12,958 → 12,288 | 655 → 363 |
| 60 s repeat | 11553 | 8,786 → 8,693 | 22 → 1 | 17,766 → 17,637 | 415 → 302 |
| 100 s repeat | 1066 | 0 → 0 | 159 → 137 | 783 → 698 | 421 → 330 |
| 100 s repeat | 15695 | 4,910 → 4,290 | 1 → 1 | 4,917 → 4,296 | 4,579 → 3,801 |
| 60 s additional | 11196 | 8,380 → 8,064 | 69 → 23 | 11,839 → 11,447 | 656 → 368 |
| 60 s additional | 11553 | 8,668 → 8,584 | 17 → 1 | 17,566 → 17,441 | 407 → 311 |
| 60 s reversed | 11196 | 8,390 → 8,085 | 76 → 23 | 11,863 → 11,473 | 656 → 387 |
| 60 s reversed | 11553 | 8,673 → 8,583 | 17 → 1 | 17,571 → 17,440 | 427 → 297 |

Across all six comparisons each candidate trace covered the fixed
82 and 72 exclusions and the full 2,768 and 2,864 pairs respectively.
All matched runs agreed on named closure, empty classes and consistency
status. They remained incomplete.

Across the four short comparisons individual pair timeouts summed to
222 versus 79 on 11196 and 60 versus 4 on 11553. The second short
comparison on 11196 regressed from 23 to 32. UBERON_2001950 accounted
for 31 of those 32. Both targets had fewer unvisited roots and fewer
total timeout markers in every comparison. The 100 s improvements
on 11553 were small, just 15 and 9 additional roots.

On 15695 peak process RSS dropped by 764 and 778 MiB. Time to label
construction fell from 26.95 to 21.47 s and from 28.84 to 23.62 s.
All four traces recorded 2,555,890 initial facts. Unvisited roots fell
by 424 and 620. On 1066 every run visited all roots.

The release library suites passed 462 reasoner, 131 saturation and 445
core tests. All seven inverse-path reductions, 67 original conclusions,
four module controls and indexed verifier checks passed. Indexed
selection agreed with a full scan on 512 roots of 15695. The separate
full-source replay verified all 5,632 pairs in 13.52 s, including 95
extended retries.

At 3 s, 179/181 broader inputs agreed, including all 153 finished by
both builds. On 11695 only the candidate reached a consistency verdict.
HermiT confirmed consistency. The named hierarchies agreed. On 7361
the candidate added 1,482 links as both builds timed out during
preparation. At 5 s, 23/24 stress inputs agreed, including all 21
finished by both builds. On 10019 the candidate added two links and
missed one. No disputed link involved a finite attempt.

HermiT confirmed all 1,485 disputed links. For each subject the check
tested whether the subject could violate the conjunction of its
disputed parents. Both builds recovered every disputed link and
agreed on all three hierarchies at 15 s. On 7361 only the candidate
reached a consistency verdict at 15 s. Both agreed at 30 s. These
reruns remained incomplete. HermiT also verified all 961 and 962
distinct candidate refutations on 1066, and 112 on 5260 and 109 on
7712 in the separate 3 s and 15 s audits.

### Stabilizing large groups of parents after e2ed0f2

On 11196 the 31 pair timeouts at UBERON_2001950 were distinct from
its priority exclusion against Status. A second root, UBERON_2001749,
had 22 timeouts together. None of the 53 pairs were in the 5,632-pair
module suite. The two rows are now in
`scripts/ore-modules/11196.frontier.tsv`. The module README gives
commands to replay them and to check both trace manifests.

In a diagnostic search over the original ontology, a size-15 model
excluded all 31 targets in 341 ms. None of the other tested sizes
(4, 6, 8 through 14 and 16) did that within 550 ms per search.
Size 13 excluded the other 22 in 142 ms. These are observations
about solver performance. They give no lower bound on model size.

In the extended walk, candidates left after local model checks wait
until the known parents have been traversed. For eight or more
remaining candidates the solver requests all exclusions together in
fresh domains of 13 and then 15 elements, allowing up to 400 and
1,100 ms within the global deadline. Only a verified model can
remove candidates. Unresolved candidates return to the ordinary
walk in discovery order, including traversal of children when the
tableau proves a parent. No timeout records are erased. The
`FRONTIER_BATCH` trace reports the original and remaining counts.

In the timed large-model mode the fallback wedge label attempt now
gets at most 1 ms. The class probe phase ends at the earlier of the
existing 51% cutoff and 10.2% of the post-preparation budget after
labels finish. For roots without witnesses in a constrained walk
with retries enabled, try size six for up to 16 ms before repeating
the smaller search. The scheduler uses no class or ontology IDs.

Baseline e2ed0f2 and the candidate used identical input hashes and
release flags with one Rayon worker per process. Four matched pairs
ran concurrently at 100 s. The target repeats and first 60 s runs
overlapped the broader evaluation. The other repeats overlapped the
second 60 s runs. The last two 60 s comparisons ran without the
broader suite, reversing target order for the last comparison. The
first of these overlapped a test build. Values run from baseline to
candidate. Individual timeouts count unresolved pair probes. A
frontier cut can still leave an entire subtree unvisited when this
count is zero.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 137 → 143 | 748 → 767 | 359 → 367 |
| 100 s | 11196 | 7,202 → 6,994 | 23 → 27 | 10,427 → 10,389 | 369 → 371 |
| 100 s | 11553 | 8,434 → 8,249 | 1 → 0 | 17,104 → 16,985 | 304 → 311 |
| 100 s | 15695 | 6,909 → 4,764 | 4 → 0 | 6,916 → 4,768 | 3,784 → 3,830 |
| 100 s repeat | 11196 | 7,360 → 7,049 | 32 → 0 | 10,584 → 10,445 | 369 → 392 |
| 100 s repeat | 11553 | 8,442 → 8,267 | 1 → 18 | 17,124 → 17,025 | 302 → 316 |
| 60 s | 11196 | 8,393 → 8,348 | 23 → 0 | 12,283 → 11,805 | 390 → 368 |
| 60 s | 11553 | 8,644 → 8,443 | 1 → 0 | 17,590 → 17,235 | 312 → 308 |
| 60 s repeat | 11196 | 8,508 → 8,422 | 32 → 0 | 12,083 → 11,870 | 390 → 367 |
| 60 s repeat | 11553 | 8,684 → 8,450 | 1 → 0 | 17,617 → 17,237 | 292 → 311 |
| 100 s repeat | 1066 | 0 → 0 | 135 → 130 | 746 → 688 | 363 → 323 |
| 100 s repeat | 15695 | 4,133 → 4,071 | 1 → 0 | 4,140 → 4,075 | 3,791 → 3,819 |
| 60 s additional | 11196 | 8,074 → 7,680 | 23 → 0 | 11,493 → 11,128 | 392 → 366 |
| 60 s additional | 11553 | 8,599 → 8,385 | 1 → 0 | 17,488 → 17,173 | 287 → 311 |
| 60 s reversed | 11196 | 8,036 → 7,555 | 23 → 0 | 11,416 → 10,963 | 392 → 393 |
| 60 s reversed | 11553 | 8,583 → 8,373 | 1 → 0 | 17,440 → 17,154 | 318 → 322 |

All matched runs agreed on named closure, empty classes and consistency
status. They remained incomplete. All six target comparisons retained
82/82 and 72/72 priority exclusions and all 5,632 module pairs. All six
verified the 31 additional exclusions at UBERON_2001950 plus Status.
The baseline missed the 31 in one run at each deadline. The new group
search recovered them in 1,237 ms at 100 s and 1,188 ms at 60 s. In the
other four runs they already had evidence. The 22 additional exclusions
at UBERON_2001749 had evidence in five runs. The second 60 s run ended
without evidence for that group. In separate direct replays with eight
concurrent processes over three rounds, 24/24 trials verified both groups.

Unvisited roots decreased on both targets in every comparison. Across
four 60 s runs they decreased by 1,006 on 11196 and 859 on 11553.
Individual pair timeouts summed to 105 versus zero at 60 s. At 100 s,
27 on UBERON_2001843 and 18 on UBERON_0003210 remained in different
runs. Individual pair timeouts rose on 11553 in the repeat and on
11196 in the first run. On 1066 the first run added 19 total timeout
markers and the repeat removed 58. Peak memory on 15695 rose by
46 and 28 MiB.

The release suites passed 464 reasoner, 131 saturation and 445 core
library tests. A walk test with an incomplete initial closure checks
that all eight entailed parents go back to individual checks after a
failed group and the walk reaches a child. The private-solver tests
cover expired deadlines and impossible exclusions. All four module
controls, seven inverse-path reductions, 67 original conclusions and
indexed checks passed. The separate replay verified 5,632 pairs in
13.59 s, including 95 extended retries.

The 3 s broader differential agreed on all 181 inputs. Both builds
finished on 153. The 5 s stress differential agreed on all 24, with
21 finished on both sides. HermiT verified the 961 and 962 distinct
candidate refutations in the two 1066 runs and all 109 on 5260 and
114 on 7712 in the separate 3 s and 15 s audits.

## Short walks and groups with multiple existential restrictions

The previous walk could spend its remaining time on individual searches
before trying all unresolved parents together. The extended walk now
tries sizes 11 and 10 before batching, or goes straight to the batch
after a successful rescue. It defers the other focused searches until
individual checks resume. With no cached row it caps the initial local
search at 18 ms during collection. Fewer than eight pending candidates
still go back to individual checks.

The frontier search counts direct existential restrictions and distinct
roles on the root. With multiple roles it tries size 13 with element
ordering, then size 11 without ordering. For multiple restrictions on
one role it tries 13, 11 and 14 without ordering. Other roots retain
sizes 13 and 15, with up to 1.5 s on the latter. Ordering can
exclude valid models when individuals are pinned. Only a verified
witness can exclude a parent. Failed searches supply no positive inference.

A first version left 15 candidates on UBERON_0003210 after its large
row timed out. Changing the assumptions made that group harder to solve
than the original 18. During collection a full-budget row without a
witness now gets up to 1 s when the selection index shows multiple
roles and at least a quarter of the restrictions repeat a role.
The first ordered dense search can use up to 950 ms within that time.
All attempts respect the global deadline.

On the opt-in large walk, the label fallback gets up to 450 microseconds.
After labelling, class probes get up to 5.1% of the post-preparation
budget, still subject to the 51% cutoff. When early probes timed out
and no more than three quarters of labels have finite witnesses, the
walk reserves at least half the remaining time capped at 16 s for
individual roots. No ontology or class identifiers enter the scheduler.

The baseline was 7988878. Both builds used matching input hashes,
release flags, one Rayon thread per process and the same global deadlines.
The initial four comparisons overlapped release tests and other benchmark runs.
The second target comparisons and first 60 s runs overlapped the broader
suite. The second 60 s runs overlapped the 1066 and 15695 repeats,
a test build and extra audits.
The additional and reversed runs used opposite input orders.
The last two 60 s comparisons ran together with eight classifiers. Values run from
baseline to candidate. Pair timeouts exclude roots the walk never visited.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 161 → 164 | 745 → 750 | 340 → 363 |
| 100 s | 11196 | 7,148 → 7,028 | 0 → 0 | 10,556 → 10,488 | 388 → 378 |
| 100 s | 11553 | 8,294 → 8,245 | 0 → 0 | 17,035 → 17,048 | 313 → 311 |
| 100 s | 15695 | 6,373 → 6,467 | 0 → 0 | 6,378 → 6,471 | 3,765 → 3,821 |
| 100 s repeat | 11196 | 7,022 → 6,923 | 0 → 0 | 10,415 → 10,380 | 388 → 369 |
| 100 s repeat | 11553 | 8,263 → 8,215 | 18 → 0 | 17,023 → 17,012 | 314 → 297 |
| 60 s | 11196 | 8,368 → 8,368 | 0 → 0 | 11,822 → 11,839 | 369 → 393 |
| 60 s | 11553 | 8,437 → 8,411 | 0 → 0 | 17,230 → 17,214 | 289 → 310 |
| 60 s repeat | 11196 | 8,538 → 8,441 | 83 → 0 | 12,072 → 11,909 | 369 → 393 |
| 60 s repeat | 11553 | 8,463 → 8,413 | 0 → 54 | 17,254 → 17,271 | 291 → 317 |
| 100 s repeat | 1066 | 0 → 0 | 152 → 165 | 730 → 789 | 359 → 336 |
| 100 s repeat | 15695 | 4,773 → 4,708 | 0 → 0 | 4,777 → 4,713 | 3,821 → 3,819 |
| 60 s additional | 11196 | 7,603 → 7,402 | 0 → 0 | 11,012 → 10,860 | 391 → 394 |
| 60 s additional | 11553 | 8,387 → 8,310 | 0 → 0 | 17,168 → 17,105 | 311 → 317 |
| 60 s reversed | 11196 | 7,647 → 7,443 | 0 → 0 | 11,056 → 10,902 | 364 → 367 |
| 60 s reversed | 11553 | 8,383 → 8,313 | 0 → 0 | 17,164 → 17,108 | 334 → 314 |
| 60 s concurrent A | 11196 | 8,200 → 8,059 | 0 → 0 | 11,641 → 11,528 | 392 → 366 |
| 60 s concurrent A | 11553 | 8,421 → 8,376 | 0 → 0 | 17,205 → 17,176 | 309 → 313 |
| 60 s concurrent B | 11196 | 8,195 → 8,078 | 0 → 0 | 11,634 → 11,546 | 391 → 394 |
| 60 s concurrent B | 11553 | 8,430 → 8,378 | 0 → 0 | 17,216 → 17,180 | 304 → 322 |

All matched comparisons agreed on named closure, empty classes and
consistency status. All remained incomplete. All eight target comparisons
retained verified evidence for the 154 priority pairs (82 and 72) and
the entire 5,632-pair suite (2,768 and 2,864). Seven of eight also
verified all 98 additional exclusions. All eight covered the 31
additional exclusions at UBERON_2001950.

Summed over two 100 s runs, unvisited roots fell by 219 on 11196
and 97 on 11553. Over six 60 s runs they fell by 760 and 320.
One 60 s comparison tied on 11196. The other 15 target comparisons
improved. Individual pair timeouts on both targets combined fell
from 101 to 54, with all 54 on 11553 in one run. On 1066 total
markers rose by 5 and 59. On 15695 unvisited roots rose by 94
then fell by 65. Peak memory there rose by 56 MiB then fell by
2 MiB. Timing and memory varied with concurrent work.

The four groups in the frontier manifests are disjoint from the module
suite. They contain 22 exclusions at UBERON_2001749, 27 at UBERON_2001843,
18 at UBERON_0003210 and 31 at UBERON_2001950. The Status exclusion for
UBERON_2001950 remains in the priority suite. Direct replays cleared
evidence between roots and allowed two seconds per group. All 24 trials
with eight workers and all 32 with sixteen verified every exclusion.
A preliminary version with only 1.1 s for the size-15 attempt timed
out on UBERON_2001950 in 24/24 trials with eight replay workers
competing with eight classifiers.

In the second 60 s comparison, the candidate ran out of time while
trying a larger group of 151 parents at UBERON_2001749 and did not
reach UBERON_2001843. On 11553 an earlier root, UBERON_0002724,
accounted for 54 pair timeouts. UBERON_0003210 had only 791 ms
left for its batch. Just four of the 67 exclusions on the three
requested roots had evidence in that comparison. Zero pair timeouts
on a root can also mean the walk stopped before checking it.

The release library suites passed 466 reasoner, 131 saturation and 445
core tests. New tests exercise the mixed-role budget and a pinned
individual for which an unrestricted retry is necessary. Formatting,
Clippy, four module controls, seven inverse-path reductions, all 67
original conclusions and the indexed checks passed. The independent
5,632-pair replay took 14.38 s with 95 extended retries. HermiT
confirmed all 1,041 and 962 distinct trusted refutations on 1066,
including 80 unique to the candidate in the first run. Separate
audits at 3 and 15 s confirmed all 107 on 5260 and 106 on 7712.

The 3 s differential agreed on all 181 broader inputs, with 153
finished on both builds. At 5 s the stress suite agreed on 23/24,
with 21 finished on both. On 10019 the candidate omitted
SulfinicAcidGeneralGroup and SulfoxideGroup as subclasses of
OrganicSulfurGroup. In three further 5 s comparisons the candidate
gained three, gained two and lost two links. The third varying link
was SulfoxideGroup under SulfinicAcidGeneralGroup. HermiT confirmed
all three by finding each subclass intersected with the complement
of its proposed parent unsatisfiable. Neither build reached finite
search on this input. Both returned the same 162 named links at 15 s,
including all three, and both still reported incomplete.

## Sharing a timed hierarchy walk across roots

In the extended finite walk, one root now has a shared deadline of
3.5 s or the time remaining in the walk, whichever is shorter. This
covers local models, focused probes, rescue, frontier batches and
tableau checks together. On expiry the ordinary incomplete-walk path
records an unresolved pair and preserves the parents proved so far.
The next root gets its own deadline. Root order and tier placement
are unchanged. No timeout or failed finite search supplies a logical
conclusion. Standard walks and calls without a global deadline retain
their previous deadline handling.

For large walks, the early wedge fallback now gets up to 150 microseconds.
Individual class probes get up to 2.55% of the post-preparation budget
after labels, still subject to the 51% cutoff. In the constrained branch
with at most three quarters of labels witnessed, the time withheld
from grouped searches is at least the smaller of 60% of the remaining
walk and 18.5 s. The existing limit of 75% for grouping still applies.
With timing enabled, ROOT_COST reports roots taking at least 100 ms,
their elapsed time, remaining global time (both in ms) and timeout count.

The original 550 ms limit for the first focused attempt could expire
just before a witness was found. In three pilot runs with twelve
classifiers, the first size-11 model at UBERON_2001749 took 561–586 ms.
A size-10 follow-up took 175–185 ms. Together they left 22 candidates
that one checked model excluded. The earlier pilot left 27 candidates
and missed all 22 tracked exclusions. The extended first attempt now
gets up to 800 ms and the second retains 320 ms. The first size-9
rescue gets up to 300 ms. These limits all fit within the same root
deadline and are independent of class identifiers.

Under lighter load the longer first search sometimes left a different
set of 35 candidates on UBERON_2001843. The next batch failed to exclude
21 of the 27 tracked parents. For roots with repeated demands on a single
role and no witness after local and large searches, the walk now tries
the size-9 root-only search before the first focus. A checked model can
remove candidates before the batch. Remaining candidates still go back
to individual checks after a failed batch.

Another intermediate run missed all three priority pairs at UBERON_0011288.
When fewer than half the labels have finite witnesses in a constrained
walk with retries, the grouper now gives unknown roots with at least
three distinct direct existential roles and no repeated role an early
private size-4 attempt. This uses generality order, up to 20 ms per
attempt and at most 800 ms of the existing group budget. Unsuccessful
attempts leave the roots eligible for the regular pass. Both scheduling
hints use the selection index and leave the ontology verifier unchanged.

### Matched runs against edb77d0

Both binaries used the same release settings, flags, input hashes
and one Rayon thread per process. Four matched pairs ran together
at 100 s, initially overlapping a pilot run. The target repeats and first
60 s runs overlapped the
broader differential. The second 60 s runs overlapped the control
repeats, release tests and additional audits. Two more 60 s runs
used opposite input orders. The concurrent runs used eight classifiers
and the heavy runs used twelve. Values run from baseline to candidate.
Pair timeouts exclude unvisited roots and interrupted frontiers,
which are included in total markers.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 154 → 143 | 774 → 766 | 363 → 329 |
| 100 s | 11196 | 6,923 → 6,903 | 0 → 0 | 10,374 → 10,374 | 389 → 364 |
| 100 s | 11553 | 8,212 → 8,184 | 0 → 0 | 17,007 → 16,990 | 327 → 314 |
| 100 s | 15695 | 5,310 → 5,300 | 0 → 0 | 5,315 → 5,304 | 3,794 → 3,803 |
| 100 s repeat | 11196 | 6,965 → 6,936 | 0 → 0 | 10,418 → 10,406 | 399 → 390 |
| 100 s repeat | 11553 | 8,208 → 8,207 | 0 → 1 | 17,008 → 17,014 | 290 → 307 |
| 60 s | 11196 | 8,269 → 8,236 | 0 → 0 | 11,743 → 11,721 | 391 → 394 |
| 60 s | 11553 | 8,399 → 8,377 | 0 → 0 | 17,204 → 17,183 | 314 → 315 |
| 60 s repeat | 11196 | 8,608 → 8,674 | 0 → 0 | 12,086 → 12,164 | 373 → 397 |
| 60 s repeat | 11553 | 8,430 → 8,428 | 0 → 1 | 17,232 → 17,237 | 305 → 296 |
| 100 s repeat | 1066 | 0 → 0 | 114 → 130 | 702 → 747 | 333 → 338 |
| 100 s repeat | 15695 | 4,617 → 4,684 | 0 → 0 | 4,622 → 4,689 | 3,805 → 3,825 |
| 60 s additional | 11196 | 7,393 → 7,452 | 0 → 0 | 10,851 → 10,928 | 368 → 371 |
| 60 s additional | 11553 | 8,311 → 8,301 | 0 → 0 | 17,106 → 17,107 | 316 → 312 |
| 60 s reversed | 11196 | 7,460 → 7,474 | 0 → 0 | 10,919 → 10,950 | 364 → 369 |
| 60 s reversed | 11553 | 8,312 → 8,302 | 0 → 0 | 17,107 → 17,108 | 316 → 310 |
| 60 s concurrent A | 11196 | 8,088 → 8,133 | 0 → 0 | 11,555 → 11,616 | 366 → 368 |
| 60 s concurrent A | 11553 | 8,376 → 8,371 | 0 → 1 | 17,179 → 17,179 | 294 → 306 |
| 60 s concurrent B | 11196 | 8,082 → 8,125 | 0 → 0 | 11,549 → 11,608 | 390 → 377 |
| 60 s concurrent B | 11553 | 8,378 → 8,366 | 1 → 1 | 17,180 → 17,174 | 337 → 300 |
| 60 s heavy A | 11196 | 8,476 → 8,443 | 26 → 0 | 11,970 → 11,928 | 398 → 368 |
| 60 s heavy A | 11553 | 8,405 → 8,408 | 0 → 0 | 17,208 → 17,216 | 314 → 317 |
| 60 s heavy B | 11196 | 8,474 → 8,461 | 26 → 0 | 11,967 → 11,944 | 391 → 395 |
| 60 s heavy B | 11553 | 8,405 → 8,404 | 0 → 1 | 17,210 → 17,213 | 304 → 290 |
| 60 s heavy C | 11196 | 8,468 → 8,448 | 26 → 0 | 11,961 → 11,931 | 391 → 369 |
| 60 s heavy C | 11553 | 8,414 → 8,411 | 0 → 0 | 17,219 → 17,219 | 301 → 313 |

All matched comparisons agreed on named closure, empty classes and
consistency status. All remained incomplete. In each of 11 target
comparisons the candidate verified the 154 priority pairs (82 and 72),
the full 5,632 module pairs (2,768 and 2,864) and all 98 additional
frontier exclusions. These include the requested 22 at UBERON_2001749,
27 at UBERON_2001843 and 18 at UBERON_0003210. The baseline had
evidence for all 67 in eight comparisons. In each of the three heavy
runs it missed all 49 on 11196. A missing row counts as missing
evidence even when there were no pair calls. All 56 direct replays
of the four groups passed, including 24 with eight workers and 32
with sixteen. Each replay cleared evidence between roots.

Across two 100 s runs the candidate left 49 fewer roots unvisited
on 11196 and 29 fewer on 11553. Across nine 60 s runs it left 128
more on 11196 and 62 fewer on 11553. Individual pair timeouts on
the target ontologies fell from 79 to five. All five candidate
timeouts were on 11553. The root limit interrupted UBERON_0005412
in seven runs. Thus the reduction in individual timeouts came with
additional interrupted frontiers. The three heavy runs together
had 66 fewer unvisited roots on 11196 and one fewer on 11553.

In the second 100 s run UBERON_0005412 stopped at 3,501 ms with one
individual pair timeout and an interrupted frontier on 11553. The walk
then had 3,657 ms available. It finished UBERON_0005688 in 1,476 ms and
reached UBERON_0005702. The 60 s repeat stopped UBERON_0005412 with
1,937 ms still available. These are cooperative deadlines. Solver
polling can overshoot them slightly.

The control runs were mixed. On 1066 total timeout markers fell by 8
then rose by 45. On 15695 unvisited roots fell by 10 then rose by 67.
Peak memory there rose by 9 and 20 MiB.

The 3 s differential agreed on all 181 broader inputs, with 153
finished on both builds. At 5 s the stress suite agreed on 23/24,
with 21 finished on both. On 10019 the candidate gained two links
and missed one. Three additional 5 s comparisons gained one and
missed two, agreed, then missed three. All differences concerned
the same three links. HermiT confirmed all three by finding each
subclass intersected with the complement of its proposed parent
unsatisfiable. Neither build reached finite search on this input.
Both returned the same 162 named links at 15 s, including all three,
and both still reported incomplete.

Release library tests passed for the reasoner (468), saturation (131)
and core (445). New tests check deadline renewal, clipping to the global
deadline, preservation of an entailed parent and disposal of the private
solver. Formatting, Clippy, four module controls, seven inverse-path
reductions, 67 original inverse conclusions and the index checks passed.
Independent replay of 5,632 module pairs took 14.37 s with 95 extended
retries.
HermiT verified all 961 and 981 distinct trusted candidate refutations
on 1066, including 19 unique to the candidate in the repeat. Separate
3 s and 15 s audits confirmed all 109 on 5260 and 109 on 7712.

## Faster checks for distinct roles and more grouping on short walks

The previous search for UBERON_0005412 on 11553 timed out on a
batch of 18 parent candidates in seven of eleven runs. Comparing
the local exclusions in a successful walk and a timed-out walk
identified the targets, now in 11553.frontier.tsv. They are disjoint
from the module suite and the other four groups. In a separate
replay an unrestricted size-12 search excluded all 18 in 68 ms.
The size-13 ordered attempt did not finish in the 550 ms profiling
window.

When two or more direct existential restrictions use distinct roles
with no repeats, frontier searches now try sizes 12, 14 and 11
without ordering. The attempts get up to 550, 750 and 600 ms
respectively inside the existing root and walk deadlines. Mixed
roles with repetitions still get the ordered attempt followed by
an unrestricted retry. Exclusions require a checked model.

For constrained walks with finite witnesses on at least half and at
most three quarters of labels, the reserve for individual searches
now uses 90% of the measured label-building time, clipped to 13–18.5 s
and capped at 60% of the remaining walk. The 75% maximum for grouping
still applies. This makes more time available for narrowing verified
rows when label preparation was fast. Sparser and denser cases keep
their existing policies.

### Matched runs against 093b78c

Both builds used matching input hashes, release settings, flags
and one Rayon thread per process. Four matched pairs ran together
at 100 s. The target repeats and first 60 s runs overlapped the
broader differential. The second 60 s runs overlapped the control
repeats, release tests and additional audits. Two more runs used
opposite input orders. Concurrent and heavy runs used eight and
twelve classifiers respectively. Values run from baseline to
candidate. Individual pair timeouts exclude unvisited roots and
interrupted frontiers, both included in total markers.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s | 1066 | 0 → 0 | 137 → 136 | 750 → 745 | 336 → 321 |
| 100 s | 11196 | 6,688 → 6,681 | 0 → 0 | 10,153 → 10,144 | 392 → 392 |
| 100 s | 11553 | 8,167 → 8,154 | 0 → 0 | 16,966 → 16,956 | 313 → 312 |
| 100 s | 15695 | 4,169 → 4,110 | 0 → 0 | 4,173 → 4,114 | 3,806 → 3,836 |
| 100 s repeat | 11196 | 6,957 → 6,958 | 0 → 0 | 10,430 → 10,429 | 389 → 376 |
| 100 s repeat | 11553 | 8,208 → 8,208 | 1 → 0 | 17,016 → 17,015 | 320 → 298 |
| 60 s | 11196 | 8,315 → 8,202 | 0 → 0 | 11,800 → 11,689 | 385 → 370 |
| 60 s | 11553 | 8,399 → 8,396 | 0 → 0 | 17,207 → 17,203 | 319 → 311 |
| 60 s repeat | 11196 | 8,775 → 8,789 | 0 → 0 | 12,262 → 12,277 | 390 → 394 |
| 60 s repeat | 11553 | 8,441 → 8,437 | 1 → 0 | 17,250 → 17,245 | 329 → 295 |
| 100 s repeat | 1066 | 0 → 0 | 131 → 147 | 758 → 718 | 337 → 335 |
| 100 s repeat | 15695 | 4,777 → 4,747 | 0 → 0 | 4,783 → 4,753 | 3,826 → 3,824 |
| 60 s additional | 11196 | 7,430 → 7,219 | 0 → 0 | 10,906 → 10,694 | 390 → 370 |
| 60 s additional | 11553 | 8,295 → 8,293 | 0 → 0 | 17,101 → 17,099 | 310 → 324 |
| 60 s reversed | 11196 | 7,464 → 7,244 | 0 → 0 | 10,940 → 10,719 | 390 → 388 |
| 60 s reversed | 11553 | 8,311 → 8,304 | 0 → 0 | 17,117 → 17,110 | 314 → 331 |
| 60 s concurrent A | 11196 | 8,084 → 7,821 | 0 → 0 | 11,567 → 11,304 | 392 → 399 |
| 60 s concurrent A | 11553 | 8,367 → 8,361 | 1 → 1 | 17,176 → 17,169 | 292 → 314 |
| 60 s concurrent B | 11196 | 8,100 → 7,847 | 0 → 0 | 11,583 → 11,330 | 391 → 397 |
| 60 s concurrent B | 11553 | 8,370 → 8,366 | 1 → 0 | 17,179 → 17,172 | 299 → 313 |
| 60 s heavy A | 11196 | 8,385 → 8,228 | 0 → 0 | 11,868 → 11,711 | 368 → 370 |
| 60 s heavy A | 11553 | 8,404 → 8,399 | 0 → 0 | 17,212 → 17,206 | 335 → 318 |
| 60 s heavy B | 11196 | 8,360 → 8,255 | 0 → 0 | 11,843 → 11,738 | 391 → 371 |
| 60 s heavy B | 11553 | 8,395 → 8,397 | 1 → 0 | 17,204 → 17,205 | 312 → 292 |
| 60 s heavy C | 11196 | 8,380 → 8,246 | 0 → 0 | 11,863 → 11,729 | 396 → 387 |
| 60 s heavy C | 11553 | 8,400 → 8,392 | 0 → 0 | 17,209 → 17,198 | 328 → 315 |

All matched comparisons agreed on named closure, empty classes and
consistency status. All remained incomplete. Every candidate comparison
verified all 154 priority pairs, the full 5,632 module pairs and all
116 additional frontier exclusions. Those include the original 67 on
UBERON_2001749, UBERON_2001843 and UBERON_0003210, the 31 additional
exclusions on UBERON_2001950 and the new 18 on UBERON_0005412.

On UBERON_0005412 the baseline verified all 18 in four of eleven
walks and missed the batch in seven. The candidate verified all 18
in eleven of eleven. Median batch time fell from 1,885 ms to 107 ms,
including time spent on failed baseline attempts. The candidate range
was 83–126 ms. Median total time on the root fell from 3,500 ms to
1,578 ms. Direct replays of all five groups passed 24/24 times with
eight workers and 31/32 with sixteen. One trial stopped at UBERON_2001950
before reaching either group on 11553. Another 32 trials with sixteen
workers all passed.

At 60 s the unvisited count on 11196 fell in eight of nine comparisons.
Summed over runs it fell from 73,293 to 71,851, including 396 fewer
under twelve classifiers. The run overlapping compilation and audits
left 14 more unvisited. Label building took 22 s and the original
18.5 s cap still applied. At 100 s the total fell by six. On 11553
the totals fell by 37 at 60 s and 13 at 100 s. Individual pair
timeouts across the targets fell from five to one, on UBERON_0007289.
UBERON_0005030 also hit the root limit twice on the candidate and
once on the baseline. An interrupted frontier can leave unresolved
parents even with zero individual pair timeouts.

On 1066 total markers fell by 5 and 40, although the repeat added
16 individual pair timeouts. On 15695 unvisited roots fell by 59 and
30, with peak memory up 30 MiB then down 2 MiB.

The 3 s differential agreed on all 181 broader inputs, with 153
finished on both builds. At 5 s the stress suite agreed on 23/24,
with 21 finished on both. On 10019 the candidate gained one link
and missed two. In three more 5 s comparisons it gained three,
gained two and missed one, then missed two. All differences concerned
the same three links. HermiT confirmed all three by finding each
subclass intersected with the complement of its proposed parent
unsatisfiable. Neither build reached finite search on this input.
Both returned the same 162 named links at 15 s, including all three,
and both still reported incomplete.

Release library tests passed for the reasoner (470), saturation (131)
and core (445). New tests check the reserve bounds and the distinct-role
search, including preservation of an entailed parent and disposal of
the private solver. Formatting, Clippy, four module controls, seven
inverse-path reductions, 67 original inverse conclusions and the index
checks passed. Independent replay of 5,632 module pairs took 14.20 s
with 95 extended retries.
HermiT verified all 962 distinct trusted candidate refutations on
1066 in each run, including one unique to the candidate each time.
Separate 3 s and 15 s audits confirmed all 101 on 5260 and 98 on 7712.

## Short walk batches and profiling skipped roots

Compared with 4b4c926. The switches and checked-model requirement
are unchanged. For dense defined roots with live exclusions and no
direct existential inclusions, the private searches now try plain
domains 14 and 10. For a batch with a single direct existential,
try ordered 16 before plain 15. The long-walk split is 1,200/700 ms.
When less than 60 s remains at tier entry on a constrained large walk,
use 1,800/100 ms to avoid interrupting the ordered search. If both
row searches fail for a root with no explicit demands, that short
walk collects its candidates before focusing on individual parents.
An unsuccessful batch leaves all candidates available for the
ordinary second pass. Sparse walks reserve up to 28 s for individual
roots, still leaving at least 40% for grouping. The per-root cap
remains 3.5 s. No scheduling decision proves a subsumption.

### Longer matched runs

One baseline and candidate per input and deadline, one Rayon thread
each. The eight processes started together, overlapping other tests
for part of the run. The long runs preceded the short-walk refinements.
They entered grouping with 269–567 s remaining, so neither the
60 s branch nor the higher sparse reserve changes their policy.
Both builds produced the same consistency verdict, unsatisfiable
classes and hierarchy in each comparison. All runs were incomplete.
Candidate tracing records each skipped root after deadline expiry.
Elapsed process time exceeded the nominal limits by up to 1.42 s.
RSS includes the full process. Single runs under contention give
limited evidence about small differences.

| Budget | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 300 s | 11196 | 5,606 → 5,647 | 250 → 257 | 9,286 → 9,335 | 373 → 415 |
| 300 s | 11553 | 7,818 → 7,792 | 14 → 15 | 16,629 → 16,604 | 315 → 366 |
| 600 s | 11196 | 4,635 → 4,706 | 283 → 302 | 8,257 → 8,352 | 375 → 395 |
| 600 s | 11553 | 7,123 → 7,108 | 57 → 60 | 15,924 → 15,913 | 348 → 371 |

On both budgets the candidate covered all 5,632 module pairs,
including the 622 residual and 154 priority pairs, and all 286
separate frontier exclusions. On 11553 the baseline missed 15
of the 91 at UBERON_0005030 each time. The candidate spent
3.09–3.11 s there and 0.29–0.30 s at UBERON_0007289. On 11196
UBERON_2001950 took 0.54–0.56 s. UBERON_0012133 and UBERON_0012134
together accounted for 226 root-local timeout markers at each budget.
At 600 s they generated 224 individual PAIR records plus two
frontier stops. Distinguish these from unvisited roots.

### What the walk skipped

The rank is the number of saturation subsumers. A finite row can
exclude many candidate parents while leaving others to test.
The last three columns count first successful checked rows at each
domain size in an independent systematic sample of 192 skipped
roots per trace. See the [reproduction instructions](../scripts/ore-modules/README.md#profiling-roots-skipped-at-the-deadline).

| Budget | ORE | Rank min/median/max | Finite rows | No verdict | Median live in finite rows | 4 | 6 | 10 |
| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 300 s | 11196 | 23/34/89 | 3,059 | 2,588 | 64 | 0 | 80 | 28 |
| 600 s | 11196 | 27/36/89 | 2,441 | 2,265 | 70 | 0 | 76 | 36 |
| 300 s | 11553 | 13/27/76 | 236 | 7,556 | 4 | 0 | 7 | 41 |
| 600 s | 11553 | 17/29/76 | 136 | 6,972 | 9 | 0 | 4 | 59 |

Grouping took 92–93 s on 11196 and 142–143 s on 11553.
On 11196, many roots with a model still have wide candidate sets.
Domain 6 is worth testing for narrowing these rows. On 11553 most
skipped roots lack a verdict and most sample successes required
domain 10. The samples differ by deadline. A failed search is
inconclusive and none of these post-run models enter the timed results.

### Contention and regression checks

The reference run is 4b4c926. Initial trials that overlapped the long
runs, release builds and short tests missed entire groups. In one
100 s comparison, 11553 timed out during UBERON_0005412 before
reaching UBERON_0007289. Even with the larger walk reserve, 19
exclusions at UBERON_0005030 sometimes survived to an interrupted
batch. An experimental earlier label cutoff increased the 11196
timeout count from 12,216 to 13,994 in one overloaded comparison
and was discarded. These development runs are separate from the
final measurements below. Arbitrary overlapping loads remain untested
on the final policy.

The independent short-policy replay cleared all 286 exclusions in
each of 88 runs (three waves of eight and four waves of sixteen).
Each group started with cleared evidence. UBERON_2001950 took
765–1,250 ms for its 31 exclusions, UBERON_0005030 took 216–350 ms
for 91 and UBERON_0007289 took 174–289 ms for 79. These are batch
times, excluding earlier work in a full walk.

The release library suites passed 471 reasoner, 131 saturation and
445 core tests. Formatting, Clippy, the four module controls, seven
inverse reductions, all 67 inverse conclusions, index comparisons
and the 5,632-pair replay passed. The final module replay took
10.08 s with no extended retries.

### Final matched comparisons at 60 and 100 seconds

Each row compares the previous build with cf9a3d7. Concurrency counts
include both builds. A, B and C denote simultaneous matched pairs in
the same wave. The 60 s runs used 11196 and 11553 only. All matched
outputs agreed on consistency, unsatisfiable classes and hierarchy,
and all remained incomplete. All markers include skipped roots and
other unresolved work. Pair timeouts count individual tests only.

| Budget, processes | ORE | Unvisited roots | Pair timeouts | All markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s, 8 | 1066 | 0 → 0 | 136 → 154 | 741 → 781 | 361 → 318 |
| 100 s, 8 | 11196 | 6,703 → 6,695 | 0 → 0 | 10,168 → 10,159 | 377 → 393 |
| 100 s, 8 | 11553 | 8,165 → 8,160 | 0 → 0 | 16,965 → 16,964 | 305 → 344 |
| 100 s, 8 | 15695 | 4,099 → 4,219 | 0 → 0 | 4,103 → 4,223 | 3,796 → 3,805 |
| 60 s, 4 | 11196 | 7,196 → 7,210 | 0 → 0 | 10,672 → 10,686 | 393 → 390 |
| 60 s, 4 | 11553 | 8,290 → 8,272 | 0 → 0 | 17,096 → 17,079 | 311 → 332 |
| 60 s, 8 A | 11196 | 7,795 → 7,787 | 0 → 0 | 11,279 → 11,270 | 389 → 386 |
| 60 s, 8 A | 11553 | 8,364 → 8,386 | 0 → 0 | 17,170 → 17,195 | 311 → 350 |
| 60 s, 8 B | 11196 | 7,782 → 7,791 | 0 → 0 | 11,265 → 11,274 | 385 → 393 |
| 60 s, 8 B | 11553 | 8,367 → 8,383 | 0 → 0 | 17,173 → 17,192 | 297 → 349 |
| 60 s, 12 A | 11196 | 8,403 → 8,417 | 0 → 0 | 11,887 → 11,900 | 398 → 394 |
| 60 s, 12 A | 11553 | 8,408 → 8,416 | 0 → 0 | 17,218 → 17,224 | 307 → 329 |
| 60 s, 12 B | 11196 | 8,397 → 8,397 | 0 → 0 | 11,878 → 11,880 | 392 → 391 |
| 60 s, 12 B | 11553 | 8,408 → 8,418 | 0 → 0 | 17,215 → 17,226 | 303 → 313 |
| 60 s, 12 C | 11196 | 8,400 → 8,412 | 0 → 0 | 11,883 → 11,895 | 394 → 393 |
| 60 s, 12 C | 11553 | 8,411 → 8,422 | 0 → 0 | 17,220 → 17,231 | 295 → 349 |

The fixed evidence audit passed on all nine comparisons per ontology
including both longer deadlines. Every candidate trace covered the
5,632 module pairs, the 622 and 154 subsets, and all 286 additional
exclusions. At 12 processes the baseline missed all 79 exclusions at
UBERON_0007289 each time and all 91 at UBERON_0005030 once.
The candidate cleared the full 91 together in 236–244 ms during
walks that spent 854–863 ms on that root. At eight processes one
60 s baseline missed seven exclusions at UBERON_0007289.

The fixed groups are more stable, but the changes do not consistently
reduce the count of skipped roots. The 100 s run also recorded 18
more individual pair timeouts on 1066 and 120 more skipped roots on
15695. These results do not support enabling the experiment by default.

### Broader ORE differential and trust audit

At 3 s the builds agreed on all 181 broader inputs, with 154
complete on both. At 5 s they agreed on 23 of 24 stress inputs,
with 21 complete on both. The candidate omitted SulfoxideGroup
under SulfinicAcidGeneralGroup on 10019. In three further 5 s
comparisons it lost three links, gained one, then matched.
HermiT confirmed all three variable links by refuting each proposed
counterexample. Neither build reached finite search in the initial
5 s comparison. At 15 s both returned the same 162 named links,
including all three, and both remained incomplete.

HermiT verified all 962 distinct candidate trusted refutations on
1066. The 3 s and 15 s audits covered all 140 distinct refutations
on 5260 and 127 on 7712, with no outstanding disagreements.

## Adaptive domains and inherited obligations

The comparison uses 51bab18 as the baseline. The finite walk remains
experimental. It requires the same opt-in controls as the previous run.
The scheduler uses observed coverage, row width and direct successor
requirements. It never uses an ontology number or a class name.

* A constrained retry with at least eight live candidates in a cached
  row tries six elements within the existing 10 ms limit. At least
  99% finite coverage keeps the smaller retry and allows grouping up to
  80% of the remaining budget. A pilot that shortened the individual
  dense probes to 5 and 4 ms skipped 535 additional roots on 15695.
* After 480 misses in a block of 512 unknown rows the remaining
  grouping time goes back to the walk. The ordinary hierarchy order
  and proof requirements stay unchanged.
* When preparation finishes without cuts, a group of at least eight
  candidates can use fresh four-, six- and eight-element encodings.
  In the extended walk an undefined root without direct successor
  requirements tries ten before fourteen elements. Direct definitions
  keep the earlier ordering.
* For a fast joint miss (under 250 ms) with at least 64 candidates
  and no direct successor requirements, try root witnesses without
  the joint exclusions on domains 8, 10 and 6. Stop below eight
  survivors or at the existing deadline. Each checked model can
  rule out a target independently. The intersection of the retained
  labels is evidence for pruning only. A failed search establishes
  neither subsumption nor unsatisfiability.

### Correctness controls

The release library suites passed 472 reasoner, 131 saturation and
445 core tests. The seven reduced examples, all 67 inverse-path
conclusions and the four inverse-chain controls passed. Independent
full-model replay covered 2,768 and 2,864 module pairs. Of these,
215 needed the extended retry on 11196. Indexed selection matched
the scan for all 512 sampled roots on 15695. The scan took 3.82 s
and the index took 63 ms. This measures selection alone.

### Differential and trust checks

With six workers per comparison pool and other long runs in progress,
the 3 s ORE sample agreed on 180/181 inputs (153 complete on both).
The candidate added five links on 7361. The 5 s stress sample agreed
on 23/24 (21 complete on both), with two added links on 10019.
HermiT confirmed all seven. Both comparisons agreed at 15 s and
remained incomplete. Three further 5 s runs on 10019 gave one
difference and two matches. HermiT confirmed all three variable
links across those trials. The 15 s comparison contained 162 links.

HermiT confirmed all 100 distinct trusted refutations on 5260 and
104 on 7712 across the 3 s and 15 s audits. A preparation boundary
on 11695 had changed consistency coverage in a pilot. The 15 s
audit matched and HermiT confirmed all 33 distinct refutations.

### The two inherited frontiers

On 11196 both UBERON_0012133 and UBERON_0012134 inherit
UBERON_0012132 and therefore UBERON_0000982. The latter is equivalent
to the union of UBERON_0011134 and UBERON_0002217. Both disjuncts
are in each 226-name list. No witness can omit the complete list.
Individual exclusions can still hold in separate models.

Both the 300 s and 600 s walks removed 199 candidates per root
in the batch, leaving 27 after 1.47–1.53 s. Each root still used
the full 3.5 s cap. The 300 s trace including subsequent checked
evidence covered 205 per root, up from zero. The separate diagnostic
clears shared evidence between roots and uses the full model checker.
It has a much longer budget than the hierarchy walk.

### Profiling the 300 s unvisited roots

The sample takes 192 evenly spaced roots per ontology. A first hit
means a verified model in the independent probe, without attempting
placement in the hierarchy.

| ORE | Unknown | With evidence | First hit at 4 | At 6 | At 10 | No hit |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 11196 | 2,805 | 2,085 | 14 | 54 | 35 | 89 |
| 11553 | 7,573 | 63 | 0 | 8 | 66 | 118 |

On 11196 the probe succeeded for 71/83 sampled finite rows and
32/109 unknowns in 16.23 s total. On 11553 it succeeded for 1/2
finite rows and 73/190 unknowns in 22.35 s. This makes domain ten
a candidate for earlier use on unknown roots. The fixed order
cannot establish that starting there would be faster.

### Independent check of the 452 candidates

The full checker found separate countermodels for every pair. In the
final regression replay, each root had 27 survivors after the initial
search, five after size six, two after size eight and none after size
ten. The two replays together took 48.29 s. In a separate diagnostic
with shorter per-name limits, the last exclusion (BFO_0000004) needed
size eleven. A HermiT cross-check of that exclusion on each STAR
module timed out at 45 s. The evidence here comes from the full
ontology model checks.

### Matched runs against 51bab18

Both binaries ran on the same input hash and budget with one Rayon
thread per process and the same experimental flags. Each cell gives
baseline → candidate. Markers count timeout records, including earlier
phases. Pair cuts and unvisited roots measure different events. The
long comparisons overlapped each other and some diagnostic work.
The short comparisons below ran separately at each stated load.

| Deadline, processes | ORE | Unvisited | Pair cuts | Markers | Peak MiB |
| --- | --- | ---: | ---: | ---: | ---: |
| 100 s, 8 | 1066 | 0 → 0 | 154 → 75 | 782 → 547 | 357 → 342 |
| 100 s, 8 | 11196 | 6,747 → 4,828 | 0 → 0 | 10,213 → 8,294 | 394 → 381 |
| 100 s, 8 | 11553 | 8,163 → 7,975 | 0 → 2 | 16,966 → 16,783 | 363 → 348 |
| 100 s, 8 | 15695 | 4,413 → 4,161 | 0 → 0 | 4,417 → 4,165 | 3,805 → 3,797 |
| 60 s, 4 | 11196 | 7,267 → 5,843 | 0 → 0 | 10,743 → 9,319 | 389 → 391 |
| 60 s, 4 | 11553 | 8,275 → 8,127 | 0 → 0 | 17,082 → 16,934 | 332 → 331 |
| 60 s, 8 A | 11196 | 7,875 → 7,412 | 0 → 0 | 11,358 → 10,895 | 385 → 387 |
| 60 s, 8 A | 11553 | 8,386 → 8,191 | 0 → 0 | 17,196 → 16,999 | 331 → 318 |
| 60 s, 8 B | 11196 | 7,884 → 7,427 | 0 → 0 | 11,367 → 10,910 | 389 → 400 |
| 60 s, 8 B | 11553 | 8,386 → 8,196 | 0 → 0 | 17,195 → 17,005 | 356 → 326 |
| 60 s, 12 A | 11196 | 8,280 → 8,063 | 0 → 0 | 11,763 → 11,546 | 383 → 395 |
| 60 s, 12 A | 11553 | 8,415 → 8,228 | 0 → 0 | 17,223 → 17,036 | 333 → 339 |
| 60 s, 12 B | 11196 | 8,285 → 8,094 | 0 → 0 | 11,769 → 11,575 | 391 → 392 |
| 60 s, 12 B | 11553 | 8,411 → 8,229 | 0 → 0 | 17,219 → 17,037 | 348 → 335 |
| 60 s, 12 C | 11196 | 8,287 → 8,102 | 0 → 0 | 11,771 → 11,585 | 389 → 403 |
| 60 s, 12 C | 11553 | 8,416 → 8,228 | 0 → 0 | 17,223 → 17,035 | 330 → 347 |
| 300 s, 8 | 11196 | 6,024 → 4,890 | 254 → 42 | 9,750 → 8,424 | 416 → 406 |
| 300 s, 8 | 11553 | 7,844 → 7,636 | 14 → 26 | 16,671 → 16,484 | 365 → 350 |
| 600 s, 8 initially | 11196 | 4,544 → 3,497 | 306 → 90 | 8,290 → 7,010 | 407 → 415 |
| 600 s, 8 initially | 11553 | 7,004 → 7,026 | 163 → 85 | 15,956 → 15,907 | 364 → 364 |

Both builds returned the same consistency, unsatisfiable classes and
named taxonomy in every comparison in the table. Every classification
was incomplete. In both long walks the two inherited groups had
410/452 exclusions in the final trace, compared with 0/452 before.
On 11553 at 600 s the candidate skipped 22 more roots but cut 78
fewer individual probes. Of its 7,026 unvisited roots, 6,978 still
lacked a finite row.

All six 60 s runs reduced skipped roots on both inputs. With four
processes 11196 gained 1,424 visits. With twelve it gained 185–217.
The separate frontier replay passed 88/88 trials across three waves
of eight and four waves of sixteen processes. Each trial checked
all 286 exclusions, including all 67 on the three tracked UBERON
roots. UBERON_2001843 took 1,109–1,382 ms in those replays.

The evidence audit passed on all nine comparisons per ontology
in the table. Every candidate trace covered the 5,632 module pairs,
the 622 and 154 subsets and all 286 frontier exclusions across the
two inputs. HermiT confirmed all 960 distinct candidate trusted
refutations on 1066 in the isolated 100 s run. The two fewer
refutations than the baseline did not change the reported taxonomy.

### Additional load tests

A 100 s run alongside the 600 s comparison and profiling work
reduced timeout markers on 1066 from 271 to 209, on 11196 from
10,622 to 9,040, on 11553 from 17,065 to 16,864 and on 15695
from 7,526 to 7,075. HermiT verified all 191 distinct candidate
refutations on 1066, including 132 unique to that side. The
candidate retained all 154 priority pairs but missed 27 exclusions
at UBERON_2001843.

The first 100 s run overlapped two long comparisons, an earlier
contention suite and compilation. Under this heavier load, the
candidate missed 62 of the 154 priority pairs across the two inputs.
The baseline missed 61 priority pairs. The candidate missed the
27 exclusions on UBERON_2001843 and both missed the 79 exclusions
on UBERON_0007289. Markers rose from 1,070 to 1,178 on 1066 and
from 34,863 to 35,146 on 15695. These runs show sensitivity to
resource contention beyond the controlled comparisons. Keep the
experimental settings opt-in.
