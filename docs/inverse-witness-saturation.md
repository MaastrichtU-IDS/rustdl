# Experimental inverse-role saturation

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
