# Hand-off audit: from the Mac Codex session to the server

26 December 2026. Written by rustdl-manager (Claude) on the server.

**Verdict: the server can take over RustDL development.** The archive is complete and rebuilds. No
useful source code was found missing. **Before the Mac is wiped, keep six ZIP files** (section 4).
The hand-off's performance figures for the finite-model branch are only partly reproduced here
(section 7).

Nothing was merged, deleted or force-pushed during the audit.

## 1. Result per component

| Component | Result | Basis |
|---|---|---|
| Six expected commits | **PASS** | all exact |
| GitHub branches (30 listed) | **PASS** | 29 unchanged; `fixtures/block-guards` moved only because review cases were added today |
| Other local branch heads (98) | **PASS** | 87 available as commits, 11 rebuilt from recovery patches |
| Recovery patches (59) | **PASS** | all checksums match and all apply; 51 rebuild the recorded tree exactly; 8 external review patches have no recorded tree to compare |
| Working snapshots (24) | **PASS** | all present and reachable; 4 original HEADs exist only through their patches |
| Archived files (6,144 paths) | **PASS** | all restored, all checksums match |
| Credentials and personal data | **PASS** | none found by pattern scan; the scanner was tested on planted examples |
| Unintended corpora | **PASS** | no full ORE ontology; 2,011 small test files, largest 35 KB |
| Excluded large files (1,748 files, 82 GB) | **PARTIAL** | nearly all available or reproducible; contents of six ZIPs unknown |
| Hand-off documentation | **PARTIAL** | accurate on code; the model size limit is 16 elements, not 32 |
| PR stack #877, #880, #881 | **PARTIAL** | sound; two silent losses to resolve first |
| Server benchmark environment | **PASS** | tools and all inputs present; CPU slower than the Mac |
| Finite-model branch: soundness | **PASS for the checker** | two reporting defects before it can feed `classify` |
| Finite-model branch: baseline | **PARTIAL** | answers reproduced, coverage under time limits not |

[`reconciliation.csv`](reconciliation.csv) lists every branch, commit and snapshot.

## 2. What was checked, and the limits

- Each recovery patch was applied in a disposable worktree and compared with its recorded tree.
- `probe765` (patch) and `baseline674nested` (patch and tree) rebuild. The anchor experiment
  survives as `commit-0d0088b49c`.
- The archive describes itself as selective. Small raw files on the Mac that it does not list
  cannot be verified from here.
- The secrets check is a pattern scan, not a proof.

## 3. Unmerged branches

Neither archive branch (`codex/wip-handoff-tools`, `codex/wip-local-experiments`) should be merged.
The archived branches and snapshots hold superseded or rejected experiments. None needs to be
continued as it stands.

## 4. Still needed from the Mac

| File, in the `exports` folder | Size | Why |
|---|---|---|
| `RustDL-674-benchmark.zip` | 13 MB | contents not recorded |
| `RustDL-adaptive-seeds.zip` | 24 MB | contents not recorded |
| `RustDL-countermodel-reuse.zip` | 22 MB | contents not recorded |
| `RustDL-finite-label-cache.zip` | 22 MB | contents not recorded |
| `RustDL-incremental-SAT.zip` | 26 MB | contents not recorded |
| `RustDL-inverse-witnesses.zip` | 23 MB | contents not recorded |

They may contain two test sets that are missing here: `stalled.tsv` with the OWLAPI-checked
models (used by `fixed_query_comparison` and `replay_owlapi_models`), and the query files for
`targeted_gaps`.

**Recovery:** copy the six files to `~/rustdl/from-mac/` on the server, or attach them to a draft
release. If they are lost, the code and the main results are unaffected.

Everything else can be fetched or regenerated: 989 of the excluded files are ontologies, 442 raw
outputs, 292 programs, 15 build outputs, 2 Java tools, and 2 of the 8 archives are the ORE sample.

## 5. Open pull requests

Order: `main` ← #877 ← #880 ← #881. CI is green on all three. Tested heads: `db6e2a9f`, `a6deea2d`
and `7a798a41`. Reviews are posted on each PR.

| PR | Verdict | Outstanding |
|---|---|---|
| [#877](https://github.com/MaastrichtU-IDS/rustdl/pull/877) | **one fix first** | `881_ring_sub.ofn` silently loses `C ⊑ D`. A tested fix is described in the review. A test that the cut is reported is also missing. |
| [#880](https://github.com/MaastrichtU-IDS/rustdl/pull/880) | sound, waits for #877 | `881_order.ofn` silently loses an empty class; find the missing guard or record it |
| [#881](https://github.com/MaastrichtU-IDS/rustdl/pull/881) | ready after the other two | one test gap |

| Reproduction asked for | Result on #881 |
|---|---|
| Three `877_ring` cases, `877_label`, lost-delivery cases | all correct at 5 and 1,000 ms |
| Eleven `880_miss` cases, with `a_deep` and `a_hop` | all correct |
| Negative controls | no invented answer in about 14,100 generated files checked with HermiT |
| `880_po00707_1000ms` | 5 empty classes against 7 on `main`, reported as incomplete |
| Recheck exhaustion | reported by `classify`; not by `sat`, `subclass`, `consistent`, `realize` or `instance` |
| Scan counters (#808, #868) | both restored (code read) |
| Mutation registry | CI job green; six extra planted errors were not caught by the tests that were run, listed in the reviews |
| Soundness check | passes |
| 706 ORE files | no lasting content difference; CPU 1,218 s to 1,231 s |
| GALEN | about 12% slower (8.7 s to 9.8 s median). The Mac timed a much smaller GALEN file and could not see this. |
| Wine | unchanged |

The three previous "Fable" requests were answered by the new commits. Reviews are now done by
Claude Opus 5.6, as the maintainer decided earlier; the process is otherwise the same.

## 6. Benchmark environment

| Item | Server | Mac |
|---|---|---|
| CPU | Xeon E5-2650 v4, 2.2 GHz, 16 cores available | faster per core |
| Memory limit | 64 GB | not recorded here |
| Rust | 1.95.0, pinned | same |
| Java | 17.0.20.1 | 21 |
| HermiT and OWLAPI | through ROBOT, different build | ROBOT, different build |
| Konclude | 0.7.0 | not compared |
| ORE sample | 1,920 files | same files; all 207 recorded input checksums match |

The 24 stress inputs were not in the archive. They were rebuilt from the archived generator, and
all 24 checksums match.

[`tools/matched.py`](tools/matched.py) pins one process per core, rotates the order of the builds,
and records commit, build flags, checksums, CPU, wall time, memory, limits and completeness per
run. Deliberate overload runs need `--contention`. It writes to memory while timing: a first set
of runs was discarded because trace output to the network disk slowed the experimental builds up to
fifty times. Other jobs ran on other cores during the timed runs; each result row records the
machine load.

## 7. Finite-model branch: baseline

Builds: `main` 375fe5e3, `51bab181` (before) and `2ff5d01b` (after the last scheduling changes).

### Answers

With the experiment on, 100 s limit, compared with `main`:

| Ontology | Difference | Independent check |
|---|---|---|
| 1066 | 66 more subsumptions | equals Konclude exactly (141,380); `main` misses these 66 |
| 15695 | 71 more subsumptions | HermiT confirms 68; 3 timed out |
| 11553 | 577 empty classes, 70 more subsumptions | HermiT confirms all |
| 11196 | 736 empty classes, 71 more subsumptions | HermiT confirms 735 of the 736 empty classes; the last one ran out of memory; none refuted |

Nothing was lost apart from links of classes now known to be empty. All four results are still
incomplete. HermiT tested the most general empty classes; everything below an empty class is
empty too.

### Coverage under a time limit

Classes not visited, before → after the scheduling changes:

| Run | Server | Mac |
|---|---|---|
| 11196, 60 s | 10,774 → 10,791 | 7,267 → 5,843 |
| 11196, 100 s | 10,221 → 10,225 | 6,747 → 4,828 |
| 11196, 300 s | 8,747 → 9,418 | 6,024 → 4,890 |
| 11196, 600 s | 8,074 → 8,300 | 4,544 → 3,497 |
| 11553, 100 s | 9,074 → 9,199 | 8,163 → 7,975 |
| 11553, 600 s | 8,470 → 8,250 | 7,004 → 7,026 |
| 1066, 100 s | 4,404 → 4,344 | 0 → 0 |

- **The gain from the scheduling changes does not reproduce**, with one exception: 79 of the 286
  frontier pairs are covered on 11553 at 300 s and 600 s, against none before.
- **15695 never finishes preparation within 100 s here**, on any build. Its memory use can
  therefore not be compared with the Mac's.
- **Cause, in part:** the search uses many fixed limits of 2 to 950 ms, tuned on a faster machine.

### Regression sets

| Set | Result on the server |
|---|---|
| 7 inverse-role examples | **PASS** |
| 67 inverse-role conclusions | **PASS** |
| 4 inverse-chain examples | **PASS** |
| 5,632 pairs | **PASS**, all verified; took 278 s (the Mac's notes say 15 s for an earlier revision) |
| 286 frontier exclusions | fail at the normal limits; **PASS** with all search limits five times longer |
| 452 difficult-root exclusions | fail at the normal limits; with longer limits the replay passes with 398 of 452 (the Mac's walk reached 410). A slower test of the first class left 1 of its 226 open |
| 622 priority pairs | **PARTIAL**: 75 closed in the replay |
| 154 priority pairs | **PARTIAL**: 90 closed in the replay; 77 in the 100 s run |

The 622 and 154 results do **not** improve with longer limits, although the Mac's notes report
154 of 154. This is unexplained. An open pair means that no countermodel was found. It is not a
wrong answer. The two UBERON classes 0012133 and 0012134 reach 199 of 226 exclusions each, the
same number the Mac reported.

### Broader comparison

- **181 ORE files at 3 s, against `main`:** 171 give the same content. Seven lose a few
  subsumptions because the extra work uses up the time; all seven say `incomplete`. Three gain.
- **24 stress files at 5 s:** same content on all; incomplete results drop from 7 to 3.
- **Overload, 12 processes on 6 cores, 60 s:** the answers stay stable on 1066 and 11553. On 11196
  the walk never starts, so none of the priority pairs is covered. The 154 pairs and the 67 UBERON
  exclusions are **not** stable under contention. On this server they are not all covered without
  contention either.

## 8. Finite-model branch: review

An independent review compared the checker with a third evaluator that does not share its code.

- **The checker is sound for the axioms it supports.** 777,540 axiom evaluations agreed. None of
  59,489 deliberately broken models was accepted. All 13 planted checker errors were caught.
- **End to end:** 1,797 generated ontologies against HermiT gave no false refutation and no invented
  subsumption.

| Requirement | Result |
|---|---|
| Only checked models are counterexamples | pass, except F1 |
| The check covers the original ontology | pass, except F1 |
| A bounded "no model" proves nothing | pass |
| Timeouts and unsupported cases stay open | pass |
| A failed joint exclusion proves nothing | pass |
| Incomplete never becomes complete | fails in a corner (F2) |
| Off by default | switches yes, but the diff also changes default storage (F4) |

**To fix**
- **F1:** an RDF/XML file that was only partly read is still treated as the complete ontology.
- **F2:** if a checked result does not fit in the store, an answer can be lost without a signal.
  Shown with a lowered limit; not reached on a real ontology.
- **F3:** on some tiny ontologies the switches lose a subsumption with most of the time unspent. It
  is reported as incomplete.
- **F4:** changes to saturation storage are active even with all switches off. They look like an
  improvement and deserve their own PR.

### Decomposition

The order differs from the hand-off in two ways: the storage change becomes a separate first PR,
and the inverse rules do not have to wait for the finite-model work.

| PR | Content | Depends on | Status |
|---|---|---|---|
| A | Saturation storage (F4) | none | needs a full ORE measurement |
| 1 | Bounded search and independent checker, as a separate command | none | **first PR; ready after F1** |
| 2 | Fixtures and certificate validation | 1 | ready |
| 3 | Indexed verification | 1, 2 | ready |
| 4 | Incremental and compact SAT | 1 | needs simplification |
| 5 | Reuse of models across classes and elements | 1, 3 | needs work (F2) |
| 6 | Inverse-role and inverse-chain rules | none | **logic ready**; needs rebase and the full soundness check |
| 7 | Scheduling, adaptive sizes and budgets | 4, 5, #881 | **research** |

Extract these from current `main` instead of rebasing the branch. Against `main` it has 6
conflicts, 5 of them in `classify.rs`.

## 9. Outstanding issues

| Item | State |
|---|---|
| [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) | fixed by the PR stack; four related shapes are still missed, also on `main` |
| [#883](https://github.com/MaastrichtU-IDS/rustdl/issues/883) | **new, found in this audit:** empty classes missed when a role is reflexive through two inverse declarations. No ORE file has the pattern. |
| [#777](https://github.com/MaastrichtU-IDS/rustdl/issues/777), [#363](https://github.com/MaastrichtU-IDS/rustdl/issues/363), [#674](https://github.com/MaastrichtU-IDS/rustdl/issues/674), [#561](https://github.com/MaastrichtU-IDS/rustdl/issues/561) | open, see the plan |
| [#775](https://github.com/MaastrichtU-IDS/rustdl/issues/775) | waiting for the reporter to rerun with 0.8.3 |
| 56 unfiled discrepancies in the archive | **resolved:** `main` agrees with HermiT on all 56, apart from occasional timeouts that are reported |
| Universal role on the left of a rule | known, reported limit (#543); decided not to build |
| horned-owl #381, #382, #385 to #389 | all still open upstream |
| Oracle defects H6 to H13 | already recorded in `docs/assurance/oracle-defects.md` |
| Oracle defects not yet recorded | one wrong KM subsumption and several HermiT misses; one small documentation PR |

**Rejected approaches, not to be repeated:** chain-blocking attempts #822, #833 and #834; the
horned-owl workarounds #850, #852 and #855; the anchor index for non-Horn search (16% slower on
11553).

**Overlaps:** the finite checker is needed by both the assurance programme (#363) and incremental
classification (#777), so it is built once, first. Only one series at a time should change
`classify.rs`.

## 10. Plan

| # | Work | Depends on | Done when |
|---|---|---|---|
| 1 | Finish #877, #880, #881 | none | both lost files are correct and are tests; merged in order |
| 2 | #883, reflexive roles | none | both examples are tests; every role property has a two-inverse test |
| 3 | Sort the 142 ORE timeouts by cause | a quiet machine | every file has one recorded cause |
| 4 | Finite PR 1, then 2 and 3 | none | broken models are rejected for every supported axiom type; F1 fixed; no change when off |
| 5 | Finite PR 6, inverse rules | full soundness check | the 7, 67 and 4 sets are tests; no unproved link |
| 6 | Finite PR A, storage | full ORE run | same content on 1,920 files; memory and time not worse |
| 7 | Finite PR 4 and 5 | 4 | F2 fixed; no loss when the store is full |
| 8 | Assurance programme (#363) | 4 | each work package closed or explained |
| 9 | Incremental classification (#777): extend the experimental version of 0.8.0 beyond its EL-style fragment | 4 | random edits give the same content as a fresh run, and are faster |
| 10 | Scheduling (finite PR 7) | 1, 7 | fixed work allowances instead of milliseconds; F3 fixed; stable under load |

Items 1 to 5 can run in parallel. The general roadmap is in
[#882](https://github.com/MaastrichtU-IDS/rustdl/pull/882).

## 11. Remaining risks

- **Correctness:** the known errors are misses. The two silent losses in the PR stack must be
  resolved before merging.
- **Performance:** GALEN about 12% slower with the PR stack.
- **Reproducibility:** results of the finite-model branch depend on machine speed until its limits
  are counted in work instead of time.
- **Evidence still open:** one empty class on 11196 that HermiT could not decide, and the unexplained difference on
  the 154 and 622 sets.

## Files

- [`results/`](results): one CSV per run group.
- [`tools/`](tools): benchmark driver, comparison scripts, HermiT check, stress-input generator, and
  `x5.patch`, the diagnostic change that makes the search limits five times longer. The scripts
  contain paths of this server.
