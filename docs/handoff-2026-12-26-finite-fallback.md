# RustDL project handoff · Verified finite fallback and inverse-role reasoning

26 December 2026 · `codex/verified-finite-fallback` · Research branch, opt-in

**Recommendation. Keep the experiment off by default.** The branch makes
more progress within fixed deadlines, especially on ORE 11196. All four
target classifications still report incomplete results. The main risks are
coverage under heavy contention, slow progress on 11553, and interactions
with changes to the underlying decision procedure.

The comparison starts at [51bab18](https://github.com/MaastrichtU-IDS/rustdl/commit/51bab181e16c6b05552445714b492663efb9621c)
and measures [2ff5d01](https://github.com/MaastrichtU-IDS/rustdl/commit/2ff5d01ba4e698dfde5091011754220fc33d99fa).
[00d5c26](https://github.com/MaastrichtU-IDS/rustdl/commit/00d5c26f4dd0a4c409fa4e92ff05f087d030774e)
adds the benchmark record. Both binaries used the experimental options.
These numbers measure the latest scheduling changes against the preceding
experiment. A comparison with current main and defaults is still needed.

## Decisions for the project manager

1. **Keep the correctness work on [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) independent.**
   A checked countermodel can disprove a proposed parent. It cannot
   repair a missed clash or justify a positive return from a blocked
   tableau. Keep those reproductions in the default path with these
   switches off, then repeat with the experiment enabled.
2. **Coordinate edits to the hierarchy walk through one integrator.**
   Reserve changes to global deadlines, incomplete flags and candidate
   order in [classify.rs](../crates/owl-dl-reasoner/src/classify.rs) for
   one series at a time. SAT search, independent checking and ontology
   reductions can proceed in parallel behind their existing interfaces.
3. **Schedule one isolated benchmark window after integration.** Record
   the main SHA, experimental SHA, hardware, concurrent jobs and build
   options. Run overload tests separately. Mixing compilations with
   timed classification changed which fixed conclusions were recovered.
4. **Review the work in separable parts.** Suggested order is regression
   fixtures and instrumentation, witness and inverse-chain rules,
   finite-model validation and evidence reuse, then scheduling.
   A decision on defaults should follow a fresh soundness and performance
   review. No merge or release decision is implied by this report.

## Objectives and completed work

The objective is to classify more of large OWL ontologies under a fixed
deadline while maintaining a clear distinction between established links,
checked counterexamples and unresolved queries.

| Work area | Activity and result | Boundary to preserve |
| --- | --- | --- |
| Positive inference | Added occurrence-specific inverse-role consequences, revisiting changed witnesses, and mirrored binary chains. Reduced unexplained positives to small ontologies. | Never promote an occurrence-specific type to the global filler. Inverse aliases require both directions. The experimental passes do not provide full proof provenance. |
| Finite search | Reused solver state by domain size across class queries. Added compact encoding, indexed axiom selection and indexed verification. Released idle solver state before expensive private searches. | Assumptions are query-local. Keep the original-axiom checker available as an independent control. |
| Evidence reuse | Reused every element of checked interpretations across classes. Intersected the observed label sets for a class to eliminate possible parents. | Each omission needs an actual witness. The intersection is not itself a model. Neither timeout nor bounded unsatisfiability establishes entailment. |
| Hierarchy construction | Reserved walk time, grouped exclusions, shared per-root allowances and instrumented preparation, encoding, solving, verification, publication and walk stops. | Keep unvisited roots, unfinished frontiers and interrupted pair tests distinct. Propagate incomplete status even if two partial outputs agree. |
| Latest policy | Select retry domains by coverage, row width and successor requirements. Stop grouping after 480 failures in 512 unknown rows. Give a fast failed joint query a bounded root-only search on sizes 8, 10 and 6. | Failed probes influence scheduling only. No ontology or UBERON identifier selects a production policy. |

The [engineering log](inverse-witness-saturation.md) contains the sequence of
experiments, earlier negative results, switches and matched tables. The
[module audit](../scripts/ore-modules/README.md) records how HermiT,
STAR locality modules and checked whole-ontology models were used.

## Results that affect planning

### The 100-second comparison

Eight classifier processes, one Rayon thread each, paired inputs.
Each cell shows the earlier build → candidate. Timeout markers are
counts in classifier diagnostics. They can come from several phases
and are not elapsed seconds or a count of incorrect answers.

| ORE | Timeout markers | Unvisited roots | Pair cutoffs | Peak MiB | Interpretation |
| --- | ---: | ---: | ---: | ---: | --- |
| 1066 | 782 → 547 | 0 → 0 | 154 → 75 | 357 → 342 | Fewer individual probes exhausted their allowances. |
| 11196 | 10,213 → 8,294 | 6,747 → 4,828 | 0 → 0 | 394 → 381 | Largest gain in root visits. |
| 11553 | 16,966 → 16,783 | 8,163 → 7,975 | 0 → 2 | 363 → 348 | Small coverage improvement. |
| 15695 | 4,417 → 4,165 | 4,413 → 4,161 | 0 → 0 | 3,805 → 3,797 | Better coverage. Peak memory remains about 3.7 GiB. |

The builds agreed on named closure, empty classes and consistency status
throughout the standard matched matrix. None completed classification.
The 1066 candidate had 960 distinct trusted refutations. HermiT confirmed
all 960. The baseline had 962, with no change in reported taxonomy.

### Longer walks and the two difficult roots

| Budget | 11196 unvisited | 11553 unvisited |
| --- | ---: | ---: |
| 60 s, four processes | 7,267 → 5,843 | 8,275 → 8,127 |
| 300 s | 6,024 → 4,890 | 7,844 → 7,636 |
| 600 s | 4,544 → 3,497 | 7,004 → 7,026 |

The long tests overlapped each other and some diagnostics. On 11553 at
600 s, pair cutoffs fell from 163 to 85 while 22 more roots went
unvisited. Of the 7,026 skipped roots, 6,978 lacked a finite row.
A longer deadline alone has limited benefit with the current ordering.

For UBERON_0012133 and UBERON_0012134, each list of 226 candidates
contains **both** disjuncts of an inherited union. A single model
cannot omit them together. Separate models can refute the two links
independently. The new batch removed 199 candidates per root. Each
long walk ultimately recorded evidence for 205 per root, up from zero.
Both roots still consumed 3.5 s each. A separate 48.29 s replay using
the full ontology checker resolved all 452 pairs. The **42-pair gap**
measures the cost of obtaining evidence inside the walk. It is not
evidence of 42 missing positive subsumptions. HermiT timed out on the
last BFO_0000004 cross-checks, so those results rely on verified models.

The same distinction applies to the earlier 5,632 traced pairs. All were
refuted. That sample says nothing about unvisited pairs. New positive
inference work should start with an independently established entailment.

### Regression coverage and limits

- Release library tests passed for the reasoner (472), saturation (131)
  and core (445). All seven inverse-path reductions, 67 original
  inverse-path conclusions and four inverse-chain controls passed.
- Every one of nine standard comparisons per ontology retained the
  5,632 module exclusions, the nested 622 and 154 subsets, and all 286
  frontier exclusions across the two inputs. The 67 tracked UBERON
  exclusions belong to the frontier set. They are distinct from the
  67 positive inverse-path checks above. Do not add overlapping sets.
- The standalone frontier replay passed 88/88 trials with eight or
  sixteen processes. All six 60 s comparisons visited more roots on
  both ontologies. At twelve processes 11196 gained only 185–217 visits.
- A separate 100 s comparison alongside long-running work kept the 154
  priority pairs but missed 27 UBERON_2001843 exclusions. Under heavier
  overlap the candidate missed 62 priority pairs and the baseline 61.
  Both missed 79 UBERON_0007289 exclusions. Timeout counts worsened on
  1066 and 15695. Neither stress condition is a standard matrix pass.
- The 3 s ORE sample agreed on 180/181 inputs, with 153 complete on
  both. The 5 s stress sample agreed on 23/24, with 21 complete on both.
  HermiT confirmed five additional links on 7361 and two on 10019.
  Both comparisons agreed at 15 s and remained incomplete. HermiT
  also confirmed the distinct trusted refutations audited on 5260
  (100), 7712 (104) and 11695 (33). These checks cover selected
  decisions and cannot certify all unobserved reasoning paths.

## Coordination with other RustDL work

These are proposed responsibilities, not assignments. Issue and PR
states were checked on 26 December. Recheck them when integrating.

| Parallel work | Interface or risk | Requested coordination |
| --- | --- | --- |
| Blocking and parent delivery, [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876), [#877](https://github.com/MaastrichtU-IDS/rustdl/pull/877), [#880](https://github.com/MaastrichtU-IDS/rustdl/pull/880) | The open fixes change when a witness can be accepted or a generator must be revisited. Changed fallback costs can shift coverage. | Preserve the stacked review order of #877 then #880. Recheck the ring cases, a_deep and a_hop on the agreed base. Keep the initial diagnosis independent of SAT pruning. |
| Search budgets, [#868](https://github.com/MaastrichtU-IDS/rustdl/pull/868) | Disjunction work limits and the hierarchy wall clock operate at different levels. | Confirm inclusion in the selected main revision. Preserve scan counters and incomplete signals. Compare a main-only build with the same base plus this branch before attributing gains. |
| SAT search and validation | [Search](../crates/owl-dl-reasoner/src/finite/search.rs), [verification](../crates/owl-dl-reasoner/src/finite/verify.rs) and [evidence storage](../crates/owl-dl-reasoner/src/finite.rs) share source and class identities. | Keep cache lifetime tied to the source ontology. Require a separate invalidation design before reusing evidence across ontology edits. Keep search tuning separate from checker changes. |
| Saturation and explanations | [Witness rules](../crates/owl-dl-saturation/src/witness.rs) use local occurrences. Proof recording needs explicit support for the inference path. | Review provenance and negative controls before exposing the new rules to explanation consumers. |
| Benchmarking and release | Wall-clock cutoffs make apparently identical trials diverge under load. | Separate controlled and overload results. Retain the exact source hashes and report coverage as well as runtime and RSS. |

## Next experiments and proposed acceptance criteria

1. **11553 first.** Compare an early size-ten probe against the current
   order for unknown roots. In a 192-root sample from the 300 s walk,
   74 yielded a model and 66 first succeeded at ten. On 11196 the
   corresponding figures were 103 and 35. Fixed order confounds cost
   and success. Alternate the order on the same roots, then require
   repeatable reductions in skipped roots and cutoffs at 60, 300 and
   600 s before changing the policy.
2. **Close the timed 42-pair gap.** Track disjunctive alternatives
   separately after a fast joint conflict. Try the remaining names in
   small batches using the retained evidence. Target 452/452 inside
   the existing walk budget without sacrificing visits elsewhere.
   Keep the slow independent test as a control.
3. **Stabilize overload behavior.** Evaluate deterministic SAT work
   allowances inside the global deadline. Record interruptions by
   encoding, solver and verification stage. Repeat the overlapping
   workloads, require all 154 priority pairs and 67 UBERON exclusions,
   and identify every missing pair when a run falls short.
4. **Protect 1066 and 15695.** Recheck pair cutoffs on 1066 and memory
   by phase on 15695. Avoid expanding the solver pool until a matched
   run demonstrates lower peak memory without giving up coverage.
5. **Before integration.** Freeze a current main baseline after the
   related correctness changes, run the defaults and opt-in setup on
   that base, repeat the fixed manifests and broader differential,
   and obtain independent review of any new positive conclusion or
   trusted refutation. Keep every unresolved verdict explicit.

## Evidence and reproduction

The [comparison ledger](finite-fallback-2026-12-26.csv) has one row per
paired run, 235 rows total. It includes 20 standard comparisons, eight
additional load comparisons, 181 broader inputs, 24 stress inputs and
two longer rechecks. Repeated inputs are intentional. The ledger contains
measurements and SHA-256 identifiers, not ontology files or raw traces.

- `base` and `candidate` map to the commits above. Wall and CPU are
  seconds. RSS is peak bytes per process. Blank walk counters mean
  no recorded walk summary. A zero is a measured count.
- `same_taxonomy` compares named closure, including equivalence.
  `same_consistency` includes the undetermined status. `both_finished`
  means neither output flagged incompleteness. Agreement is independent
  of completeness. The short differential used six workers per pool.
- Build each revision in release mode with the compact allocator and
  one Rayon thread per classifier. Use the same input hash and budget
  on each side. The recorded experiment used the following settings
  for the standard matrix. Use the long-walk trace option for the 300 s
  and 600 s comparisons. Enable evidence tracing on 11196 and 11553.

```sh
export CARGO_PROFILE_RELEASE_LTO=false CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16
cargo build --release --locked -p owl-dl-cli --features compact-allocator
export RAYON_NUM_THREADS=1 RUSTDL_TIMING=1 RUSTDL_AUDIT_TRUST=1
export RUSTDL_FINITE_LABELS=1 RUSTDL_SAT_WITNESS=1 RUSTDL_FINITE_COVER=1
export RUSTDL_FINITE_WALK=1 RUSTDL_FINITE_INDEX=1 RUSTDL_VERIFY_INDEX=1
export RUSTDL_COMPACT_SAT=1 RUSTDL_PARENT_RETRY=1 RUSTDL_WALK_ORDER=1
export RUSTDL_SHARED_PAIR_BUDGET=1 RUSTDL_LOCAL_PROBE=1 RUSTDL_POSITIVE=1
export RUSTDL_INVERSE_CHAINS=1 RUSTDL_LARGE_PROBE=1 RUSTDL_TRACE_PAIRS=1
# Example for one long-run arm. Supply the original ORE directory.
RUSTDL_TRACE_EVIDENCE=1 RUSTDL_TRACE_UNVISITED=1 RUSTDL_AUDIT_TRUST=0 \
  target/release/rustdl classify --json --global-timeout-ms 300000 \
  "$RUSTDL_ORE_DIR/ore_ont_11196.owl" >11196.json 2>11196.log
```

See the [manifest instructions](../scripts/ore-modules/README.md)
for replay and coverage commands and the [matched tables](inverse-witness-saturation.md#matched-runs-against-51bab18)
for individual deadlines. The external corpus and local run orchestrator
are not bundled. The example runs one classifier, without reproducing
the concurrent workload.
