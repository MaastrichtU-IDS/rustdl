# Wedge nominal-parent guard: known residuals (#675, PR #676)

`RUSTDL_WEDGE_NOMINAL_PARENT_GUARD` (default ON) makes the consistency and classify wedges refuse a
pair block under a nominal parent. It also changes two merge rules:
- a merge keeps the nominal (or the older of two nominal nodes);
- a tree node merged into a nominal-carrying node has its subtree pruned.

Three residuals were found in review. None is a wrong answer: each is a stall or a cost, and each is
signalled (`unknown`, `incomplete`, `consistency_undetermined`). `=0` restores main's behaviour on all
three. S2 and N2′ each have a fixture and an `#[ignore]`d test that asserts main's behaviour, so the test
starts passing when the residual is fixed. S1 has a fixture but no test (see below).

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
- **Cause:** not attributed. A review build showed hundreds of thousands of pruned-survivor swaps on a
  graph of 79 nodes, which suggests a merge loop through a pruned node rather than a large search.
  That reading is unverified.

## S2: a prune-and-regenerate cycle that runs to the deadline

- **Fixture:** `crates/owl-dl-reasoner/tests/fixtures/issue675/S2_prune_regenerate_cycle_min.ofn`
  (7 axioms; HermiT: consistent).
- **Test:** `wedge_nominal_parent_guard::s2_prune_regenerate_cycle_ends`.
- **Behaviour:**
  - main: the wedge stalls at once, and classify has both signals clear (0.08 CPU-s);
  - guard on: the wedge runs to the deadline, an `∃` generation, a merge into the nominal and a prune
    repeating (about 20,000 nodes, 7,000 pruned). Classify then sets `incomplete` and
    `consistency_undetermined` (12 CPU-s). The verdict is unchanged.
- **Cause (unverified):** main leaves through the #564 merge-churn guard, which the prune no longer
  satisfies. A fix would let that guard count prunes.

## N2′: the link strip is a full scan per pruning merge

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
