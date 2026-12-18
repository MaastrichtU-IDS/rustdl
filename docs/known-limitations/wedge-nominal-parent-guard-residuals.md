# Wedge nominal-parent guard: known residuals (#675, PR #676)

`RUSTDL_WEDGE_NOMINAL_PARENT_GUARD` (default ON) makes the consistency and classify wedges refuse a
pair block under a nominal parent. It also changes two merge rules:
- a merge keeps the nominal (or the older of two nominal nodes);
- a tree node merged into a nominal-carrying node has its subtree pruned.

Three residuals were found in review. None is a wrong answer: each is a stall or a cost, and each is
signalled (`unknown`, `incomplete`, `consistency_undetermined`). `=0` restores main's behaviour on all
three. S2 is fixed (#680), N2′'s strip is fixed (#683) and its remaining cost by the scan skip
(#680); S1 remains. S1 has a fixture but no test
(see below).

## S1: a new wedge stall (`unknown` where main says `consistent`)

- **Fixture:** `crates/owl-dl-reasoner/tests/fixtures/issue675/S1_k900183_new_stall_unknown.ofn`
  (fuzz seed k900183, 16 axioms, a TBox with two nominals).
- **Test:** none. S1 reproduces only on a release build's `rustdl consistent` (`unknown`). A debug build, and the library's consistency calls, reach the tableau fall-through and answer `consistent` on both arms, so no test can tell the arms apart. Reproduce with the release pin.
- **Behaviour:**
  - main: wedge `Sat`, `consistent`, 0.24 CPU-s;
  - guard on: wedge `Stalled` at the fallback deadline, and `consistent` prints `unknown` (exit 3),
    about 10 CPU-s;
  - classify gives the same content and signals on both arms.
- **Oracle:** Konclude says consistent; HermiT did not finish in 300 s.
- **Rate:** 1 TBox in 800 fresh `q`/`k` fuzz seeds; 0 in 3,100 + 1,400 earlier seeds.
- **Moved (main 4c1fb409):** `consistent` now answers `consistent` (exit 0): the wedge still
  stalls at the deadline (10 CPU-s, against 0.25 with the guard off), and the bounded fall-through
  decides. classify still sets `consistency_undetermined`.
- **Cause (measured, #680):** not a churn and not the #376 re-fire loop (114 passes in 10 s).
  Over 334 fixpoints and about 137 search frames the live graph grows by about 20–60 nodes per
  round, to about 8,000, while about 77,000 pair blocks under a nominal parent are refused. There
  are no prunes and no NN-guard refusals. Fixpoints that build nothing still re-scan the whole
  graph, so the cost is quadratic until the deadline. A fix needs a refusal-plus-growth bound that
  holds under a deadline. On a 90-file ORE nominal sample, decides that end `Sat` reach up to
  156,072 refusals (`ore_ont_13954`, 446 nodes) and up to 116,327 nodes (`ore_ont_9654`, 0
  refusals), so neither count alone separates S1.

## S2: a prune-and-regenerate cycle that ran to the deadline (fixed by #680)

- **Fixture:** `crates/owl-dl-reasoner/tests/fixtures/issue675/S2_prune_regenerate_cycle_min.ofn`
  (7 axioms; HermiT: consistent).
- **Tests:** `wedge_nominal_parent_guard::s2_prune_regenerate_cycle_ends` (no longer ignored) and
  its control `s2_cycle_runs_to_the_deadline_when_prunes_do_not_count`.
- **Cause (measured, #680):** one Horn fixpoint built 35,573 nodes, made 35,573 merges and pruned
  11,858, with 0 NN-guard refusals. With the guard off the same cycle shows up as NN-guard
  refusals, and the #564 merge-churn guard stops it at once. With the guard on, the prune
  replaced the refusal, so the predicate's `refused × 16 ≥ built` never held.
- **Fix:** the #564 predicate counts the nodes pruned since the fixpoint began as refusals, once
  the fixpoint has built 16 times the nodes it started with (`RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`,
  default on, `=0` reverts). The fixpoint stops with `Stalled` at once. `consistent` drops from
  10.0 to 0.01–0.03 CPU-s, and classify from 12.0 to 0.13 CPU-s with `consistency_undetermined`
  false. The verdict is unchanged. The stop only ever returns `Stalled`.
- **Why the growth condition:** a prune alone is not a cycle. The consistency wedge makes every
  `ABox` individual a nominal. On S2's `TBox` without its cycle plus N individuals (Fable's review
  inputs, Konclude: consistent), each individual builds, merges and prunes a few nodes. Counting
  every prune stopped that finite fixpoint (2,912 built, 2,735 merged from 1,001 nodes) and
  turned `consistent` into `unknown` from N = 300. Those fixpoints stay within about 3× their
  starting nodes; S2 regenerates without end from 2. Fixture:
  `S2_adv_300_finite_abox_prunes.ofn`, test `a_finite_abox_that_prunes_is_not_churn`.

## N2′: the link strip was a full scan per pruning merge (strip fixed by #683)

- **Test:** `owl_dl_reasoner` unit test `a_pruning_chain_does_not_scan_every_node_per_merge` (a
  200-individual chain where every witness merge prunes a child). It asserts at most one full scan.
- **Behaviour:** the strip (removing live links into pruned nodes) runs only after a merge that pruned
  something, but it scans every node each time. On `gen_prunechain.py N` (review fixture; each merge
  prunes one child), `consistent`, 3 interleaved serial reps, user CPU-s, median:

  | N | main | guard on |
  |---|---|---|
  | 2,000 | 0.13 | 0.30 |
  | 4,000 | 0.37 | 1.21 |
  | 8,000 | 1.35 | 5.74 |
  | 16,000 | 5.25, `consistent` | wedge `Stalled`, `unknown` |

- A plain chain (merges that prune nothing) matches main up to 32,000 individuals.
- **Fix:** strip from the pruned nodes' own `edges`/`preds` (their live neighbours), not from a scan
  of every node.
- **Since #683** (main 4c1fb409, `consistent`, user+sys CPU-s): the strip visits only the pruned
  nodes' neighbours, and 16,000 answers `consistent` (wedge `Sat`). The guard still costs 2.3–3.6×
  main on this chain (2,000: 0.34 vs 0.15; 8,000: 4.0–4.7 vs 1.3; 16,000: 10.4–13.0 vs 2.6–4.6),
  and both arms grow superlinearly. The skip below fires on natural input too (`ore_ont_8042`,
  `ore_ont_14334`), so the per-candidate walk was not confined to the review fixture.
- **Remaining cost fixed** (#680, the nominal-parent scan skip). A profile of the 8,000 chain
  (perf, user space, main 36261cd2, guard on) puts 82.4% of the time in the wedge's `blocked_scan`
  and 8.0% in `parent_carries_nominal` (Fable's run). Another run gave 63% and 5%, with about 22% in
  main-tableau functions (`is_blocked_anywhere`, `suspended`, `directly_blocked`), so that run
  probably also reached the main tableau. Every witness on the chain has an individual (a nominal)
  as its parent, so
  `parent_carries_nominal(np, mp)` refused every candidate, and each scan walked the whole
  parent-role bucket to refuse them one by one: O(bucket) per scan, quadratic overall. The scan now
  returns `None` at once when the blocked node's own parent carries a nominal. That is the walk's
  only possible result there, so the answer cannot change; it is counted in
  `SearchStats::nominal_parent_scan_skips`.
  - `consistent`, user CPU-s. 8,000 (3 interleaved reps): 5.4–7.6 → 0.32–0.40 (guard off
    1.2–1.35). 16,000 (1 rep): 16.0 → 0.88 (guard off 5.4). The guard-on arm is now below the
    guard-off arm.
  - **Test:** `a_witness_under_a_nominal_parent_does_not_walk_the_bucket` (200-individual chain: at
    least 150 skipped scans, at most 4 candidates refused per individual). With the early return
    removed it fails at 20,011 refusals.
