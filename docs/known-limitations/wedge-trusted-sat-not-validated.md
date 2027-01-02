# The wedge's trusted `Sat` is not validated (#661, classify half)

**Status:** partly open. Since 0.9.0 the graph is checked by default and an invalid one is not used
([below](#not-using-an-invalid-model-896-default-on)); a graph the check cannot judge is still
trusted. A sound under-approximation: every known case is a MISS (a class taken as
satisfiable, a pair as not subsumed, or `consistent: true`), never a false positive.

## What happens

The hypertableau wedge blocks a node `n` (parent `np`) on a node `m` (parent `mp`) when
`L(n) ⊆ L(m)` and `L(np) ⊆ L(mp)`: pair blocking with a *subset* condition. Unravelling replaces
`n` by a copy of `m`. The copy carries `m`'s labels and `m`'s neighbourhood, and the wedge's search
does not check that the clauses still hold around it. A clause that reads across the parent edge
(`∃R.B ⊑ X` gives `R(x,y) ∧ B(y) → X(x)`, an inverse `∀`, a `≤` on the parent) or past it (a
depth-2 or depth-3 body, a transitive or chain role) can then be violated in the unravelled
model. The graph the wedge calls `Sat` is not a model.

Unless the check finds the graph invalid, classify trusts that `Sat`
(`RUSTDL_HYPERTABLEAU_TRUST_SAT`): the class is taken as satisfiable (`RUSTDL_UNSAT_VIA_LABELS`),
and the pairs its labels refute as not subsumed.

## Guarded linear paths

In `gp4a` the two nodes and their parents have equal labels. Only one grandparent
has both guard labels. Blocking can skip the disjunction at the end of the path,
hiding the fact that both alternatives clash.

With the equal-parent guard enabled, generation checks linear clauses with
an empty head (a clash) and class tests on the starting variable. It
indexes every prefix of length at least two by its last two signed roles. It
checks matching prefixes up the generating tree, including the full path.
If the starting node has all the guard labels and the corresponding path above
the blocker lacks them or is missing, generation refuses that blocker. A cached
blocker must pass the same check with the current labels. The check adds no facts.

A failed scan counts once toward the #808 limit, even if several candidates
failed the path check. That limit applies only once the graph has more nodes
than the ontology has clauses, so each refused candidate also counts toward a
limit of 4,096 per attempt (`PATH_REFUSAL_LIMIT`), whatever the size of the
ontology. A refusal by the parent obligation check (below) counts the same way,
toward #808 and toward a limit of its own (`PARENT_REFUSAL_LIMIT`, 16,384). At
any of these limits the wedge stalls. A stall to which a refusal contributed is
retried with fresh counters and the same time slice under weaker guards, in this
order:

1. path, parent and joint reader checks;
2. without the one of path and parent that refused more candidates (parent on
   ties), since the other may hold an independent proof;
3. if the other then refused as well, the two swapped. Skipped if only one of them
   had refused in attempt 1, which the swap would repeat;
4. the joint check only;
5. pre-#837 blocking, if only the joint check refused.

The parent limit counts pairs of a node and a refused blocker. A pair counts again
only if the node has gained no class since, so a finite expansion that is refused
the same 256 blockers after each of 64 steps stays below it. An expansion that needs
more than 16,384 different pairs is still cut off, even if it would end in a clash.
The limit counts refusals without progress, so it does not bound the number of
checks; only the time budgets do. The
path limit counts every refusal. In both cases a weaker attempt can then answer
`Sat`, which is trusted: the class is missed and `incomplete` stays `false`.

Attempt 3 finds what a check can find alone when the two stalled attempt 1
together (`839_parent_and_path_stall`). An attempt that answers `Sat` ends the
order, so a class that only a later one would find is missed. A probe costs at
most five slices, and only where the guards refuse without end one after another.
A slice is an effort limit; where the caller also has an overall limit (classify's
global timeout, a bounded consistency query's own), every attempt ends there and
none starts after it.
Iterative deepening credits the time of dropped attempts to the pair's deadline,
so that the deeper levels keep the time they had without the guards, but never past
the overall limit.
Classify's shared `ABox` base (#667) saturates under a step budget, not a
time slice, and follows the same order with a separate base for each step. A base
that is unusable, or a probe that stalls, moves on to the base with weaker guards,
chosen from what the guards refused in the base and in the probe together.

Limits that a stalled guard can still exceed:

- a limit on one probe is a slice, so up to five slices can run where the
  overall limit allows it. This holds for the pair budget, for the consistency wedge's
  own budget, for each derived-equality candidate
  (`RUSTDL_CLASSIFY_DERIVED_SAME_MS`) and for the witness model that `realize`
  builds (`RUSTDL_PSEUDO_MODEL_WITNESS_MS`). Without an overall limit nothing else
  bounds them, so each can take up to four slices more than its setting;
- the overall limit itself is checked before a retry, not before the first attempt.
  That one runs to the deadline its caller passed;
- a D' base and probe have a step budget for each stage, so up to five of each.

The index is also keyed by a guard class, so denials whose guard is on no
ancestor cost nothing, and two children of one node need no check.
Denials that share their guard, their length and their last two roles and differ
only in an earlier role are still walked one by one (3,000 of them: 2.3 s before
this check, 3.1 s with it).
When a path or parent refusal contributed to a proof of emptiness, classification
also propagates emptiness through required fillers (each conjunct of a
conjunctive filler included) and subclasses before reducing the hierarchy.
Positive rules
are excluded because following their guards can duplicate recursive subtrees
even when the rule never fires. The default match plan admits eight variables
(`MAX_BODY_VARS`), so one linear path can span at most seven edges. From
depth eight the guard cannot compare the whole original path.

The regression tests cover depths 2–6 with and without `Q(a)` and with one
guard removed. The check uses exact generating roles. It does not validate
arbitrary derived edges, branching bodies or the unravelled model.

## The consistency half (#708) and what it misses

`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS` (default on) re-decides a consistency-wedge `Sat` on
the main tableau when its graph holds a *non-equality* block (`has_non_equality_block`). It
does not look at equality blocks. Generation now prevents the bad equality block on
`gp4_abox` before this independent check runs. A give-up in #708's re-decision (`d28`) also
keeps the flagged `consistent: true`.

## Fixtures and tests

`crates/owl-dl-cli/tests/fixtures/wedge_block_validation/`, pinned in
`crates/owl-dl-cli/tests/wedge_block_validation_cli.rs`:

The "default classify" column is a release build on a quiet host. Under load, or on a debug build,
the default 5 ms pair budget can also cut a pair (`incomplete: true`, fewer classes); the sentinels
run at `--pair-timeout-ms 1000`, where nothing is cut.

| fixture | shape | default classify | `HermiT` unsat |
|---|---|---|---|
| `im1` | `≤` on the parent through `∀U⁻.≤1R` | A G P Q | A G P Q |
| `cx2` | a required witness on a functional role | A B G P Q | A B G P Q |
| `joint_le` | two blocked children violate a `≤1` together | A1 A2 B G P Q | A1 A2 B G P Q |
| `joint_cl` | two blocked children violate one clause together | A1 B1 G P Q | A1 B1 G P Q |
| `d2` | depth-2 body centred at the grandparent | A G P Q | A G P Q |
| `eb2` | parent edges with different role sets | A G P P1 Q | A G P P1 Q |
| `gp4a`, `gp4b` | equality block, depth-3 body | Q | Q |
| `gp4_abox` | `gp4a` + `Q(a)` | inconsistent | inconsistent |

The default guards now recover the listed sentinel answers.
Each `_ctl` fixture has no unsatisfiable class, and `gp4_abox_ctl` is consistent,
which those tests assert. Earlier shapes are pinned elsewhere: `inv1t`, `ch2`, `ch3`, `ch2_trans` and
`par1t` in `nonsimple_regime_cli.rs`, and `pair2_abox` and the consistency sentinels in
`wedge_consistency_blocks_cli.rs`. More shapes, with `HermiT` oracles, are in the #661 review
sweeps (`cx1`, `cx2`, `inv1`, `par1`, `tr`, `eb1`, `d2_named`, `chain1`, `chain2`, `v_mark`).

## Obligations a child imposes on its parent

In `im1` and `cx2` a disjunction entails B on a U-child. Blocking can skip
that disjunction even though its outcome matters at the parent. In `im1`
the parent would acquire a maximum of one on R. Two subroles, one inverse,
make G and E count towards that maximum. In `cx2` the parent would need a
T-successor in C. Functionality forces it to coincide with the G predecessor.
The forced mergers violate disjointness in both cases.

The parent-label guard indexes one-edge rules by signed generating role.
It checks for a maximum present only at the blocker's parent, or a required
witness that competes with the incoming edge under an unqualified maximum
of one only at the blocked node's parent. It checks even equal children,
since the blocker can itself be blocked on a node with more labels.
Refusal leaves generation and merging to the ordinary rules. The checks
do not establish that a trigger must fire or that a merge is impossible.

This covers the two cases and their four-witness variants. It does not
check arbitrary paths or clashes with other neighbours. The validator
tests retain the original graphs with `RUSTDL_WEDGE_EQUAL_PARENT_LABELS=0`.

## Joint constraints at the parent

On `joint_le`, two copied children qualify for a maximum of one. The
disjointness of A1 and A2 prevents their merger. Without disjointness
a merge is possible, so a failed block alone cannot establish a clash.
On `joint_cl`, two copies supply the missing B1 and B2 witnesses for a
clause whose third condition holds on the edge back to G.

The parent-label guard checks live qualified maxima of one and indexes
multi-neighbour clauses with an empty head by signed child role. For the
latter it compares the condition on the incoming edge at the two parents.
An equal child can itself be blocked on a child with more labels, so the
check also applies to equal children and cached blockers. It refuses
reuse and leaves expansion, merging and clash detection to the usual rules.

This covers the two fixtures and their four-witness variants. It does
not count arbitrary higher maxima or validate all combinations of siblings.
The diagnostic tests turn off the parent-label guard to exercise the
original invalid graphs.

## Signals

- `completeness_guaranteed: false` on every file where this can happen; `trusted_sat_refutations`
  counts the trusted wedge `Sat` decisions. Neither says *which* answer rests on an
  unvalidated model: the correct controls carry the same flags and similar counts.
- `relies_on_trusted_consistency: true` on a `consistent: true` taken from the consistency wedge.
- Not `incomplete`: nothing was cut.

## Workarounds

Measured on v0.7.0 (release, quiet host) over the seven classify sentinels and the six controls:
- `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` or `RUSTDL_UNSAT_VIA_LABELS=0`, **with a pair budget**
  (`--pair-timeout-ms 1000`): `HermiT`'s set on all seven, and the controls stay clean. At the
  default 5 ms pair budget both are cut on most of them (`incomplete: true`, still missing classes).
- `RUSTDL_WEDGE_CONSISTENCY=0` for `consistent` (no deadline; it may not finish on hard inputs,
  wine #490).

## Why it is not fixed

Validating every block at every `Sat` exit (HermiT's validated blocking) is the known fix.
Measured on step-2 and review prototypes (the step-2 plan and review in the #661
comments):
- re-deciding each flagged exit on the main tableau runs past 150 CPU-s on galen (about 11 s at the
  defaults);
- equality blocking runs past 120 s on galen and `ore_ont_15108`;
- in a 200-file sample, 9 files had invalid models; 6 of them were adjudicated, with 0 changed answers.

## Optional class recheck (#754 and #765)

Set `RUSTDL_WEDGE_RECHECK_FLAGGED=1` for `classify` to validate label-cache
exits and retry every class in `wedge_block_validation.flagged_sat_classes`.
This is off by default. The separate diagnostic switch below also validates
other wedge exits and, by itself, leaves answers unchanged.

The retries share the prepared ontology and run in parallel on the same
worker pool as the pair probes. Each worker uses the main tableau's
single-query search and query node cap. `RUSTDL_WEDGE_RECHECK_MS` sets
the wall budget per class, starting when the worker begins the retry.
It defaults to 50 ms independently of `RUSTDL_UNSAT_PROBE_MS` and
`--pair-timeout-ms`. Zero removes the local time limit. The global
deadline still applies, including to classes waiting for a worker.

**Budget limits.** In the seven-input sweep in #827 (ten workers),
50 ms decided all flagged classes on pizza and ORE 2578. Even at 1000 ms,
502 of 1,003 retries remained undecided, including 456 of 851 on galen,
all 39 on ORE 3562 and both on ORE 5253. That narrow majority is sensitive
to machine load. No retry changed an answer on those seven inputs.

When a retry proves a class empty, classification propagates emptiness
to known subclasses, equivalent classes and classes requiring an instance
of an empty named filler (`∃R.D` or `≥n R.D` for positive n). It repeats
these steps until no further class becomes empty. A universal restriction
alone requires no witness. A cut leaves the
original answer in place unless other evidence proves it unsatisfiable.
It sets `incomplete: true`.

With the switch on, `classify --json` adds three counts inside
`wedge_block_validation`. The original flagged list stays visible.

| Field | Classes counted |
| --- | --- |
| `rechecked` | All flagged class probes, including cuts |
| `changed` | Direct unsatisfiable verdicts, excluding classes inferred empty by propagation |
| `undecided` | Probes that ran out of budget or returned no verdict |

**Limit.** A satisfiable class can still be missing a subsumption. The
retry checks class emptiness only. It does not revisit pair refutations
from the flagged graph or certify completeness. On `n7_qualmax`, for
example, four of nine flagged classes are empty and five are satisfiable.

## Known misses at the defaults (#754 and #765)

None of the collected cases is missed at the defaults any more: `classify` finds HermiT's
unsatisfiable classes on all 85 files, with the block check below and without it (measured for
0.9.0). Other inputs of these shapes can still be missed.

The cases and HermiT's answers are on branch `fixtures/codex-754`, in
`recheck-754-765/`. The recheck stays off by default. On the 34 ORE files measured in
#827 it changed no answer, and most files with flagged classes became `incomplete`.

## Not using an invalid model (#896, default on)

The diagnostic below only counts. The default since 0.9.0 (`RUSTDL_WEDGE_DISTRUST_INVALID=0`
turns it off) also acts: a wedge `Sat` found *invalid* is
not used as evidence. The wedge searches once more without the blocks at fault, and where
that gives no checked answer the main tableau decides. *Unvalidatable* exits stay
trusted; `=2` judges most of them on the unravelled model, at a high cost on some inputs.
[Blocking obligations](../assurance/blocking-obligations.md#not-using-an-invalid-model)
lists the places and what a cut reports.

One clause body that reads two or more steps leaves *every* blocked model of the ontology
unvalidatable, also where the wrong step has nothing to do with it (test
`one_two_step_body_anywhere_blinds_the_default_check`). So the default finds nothing new in such an
ontology. `RUSTDL_WEDGE_DEEP_BODIES=1` (opt-in, #892) judges these models too
([how](../assurance/blocking-obligations.md#deep-bodies-judged-on-the-unravelling-892-opt-in)) and
counts the few it cannot in `deep_unjudged`. A nominal did the same in 0.9.0. Since then a blocked model there is still never validated,
but one that breaks a clause is found (`a_wrong_model_is_found_beside_a_nominal`), unless it breaks only by
what copies add to an individual. Some models without a block are now counted as `validated` where
0.9.0 said `unvalidatable`: beside a nominal its check saw blocks that the search had refused.

## Diagnostic: `RUSTDL_WEDGE_BLOCK_VALIDATE=1` (default off)

At every top-level wedge `Sat` (classify's wedge and the consistency wedge) the flag checks the
graph's pair blocks and reports `wedge_block_validation` in `classify --json` and `consistent --json`:
`sat_exits`, `validated`, `invalid`, `unvalidatable`, `truncated`, `not_star_exits`,
`back_readable_exits`, and on `classify` `flagged_sat_classes`, the classes it answered satisfiable from a label-cache wedge `Sat` whose exit was flagged. It decides nothing: on the fixtures no answer and no other field changes (pinned
in `wedge_block_validation_cli.rs`), and with both this and the default check off the field is absent. Its cost
does move deadline cuts. With both halves (below), single-threaded user CPU, median of 3: `galen`
+41% (11.2 → 15.8 s), `ore_ont_1734` +70% (27.8 → 47.1 s). `ore_ont_12698` took 3.4x with
the block rules alone (19 to 66 s, and two runs with it on differed, as budget-truncated runs do);
it is not re-measured with the completeness half. The #661 census (`s2/census`) predates that
half. The check is in
`crates/owl-dl-tableau/src/hyper/block_validate.rs`:

- **invalid**: a block whose unravelling violates a clause, found with the parent as centre (all of
  its blocked children read with their blockers' labels at once) or the blocker as centre (its parent
  read with the blocked node's parent's labels). The graph is not a model. That does not make the
  answer wrong: the controls' graphs are invalid too.
- **unvalidatable**: any block, equality blocks included, when some clause body reaches past a node's
  neighbours or has no match plan (`gp4a`, `d2`, transitive and chain roles), or (unless a block is
  found invalid) some head puts an `∃`/`≥`/`≤` on a variable other than the centre (`x1`, `x2`:
  `P ⊑ ∀R.∃R⁻.K` read at the parent), in a pool with nominal
  classes (also only unless found invalid), or under single blocking; and per block: different parent-edge role sets, a merged-away or
  pruned blocker, a pruned parent (one merged away is read as the node it was merged into),
  an edge outside the tree, a `≤` the copy may push onto the parent (`im1`),
  or the check's step budget running out (`truncated`).
- **validated**: every block passed, and every clause holds at every node of the unravelling. The
  claim holds only as far as the local check does.

**The completeness half (after #751, `late1`).** The wedge does not expand a node that was blocked
when its `∃` fired and is no longer blocked at the end (its labels, or its parent's, grew past its
blocker): the #376 re-fire of a blocked skip runs only on pools with nominals. Such a graph can hold
no block at all and still not be a model. With the #671 encoding every `late1` clause is a star,
so #751's check read all 86 exits as validated, and `P`, `PM`, `Q`, `X` (unsat for `HermiT`) went
unflagged (#754 is the engine defect). The check now also re-matches every clause at every node of
the unravelling: the roots (live unblocked nodes with no live parent: none, a pruned one that
spared a nominal-carrying child, or one merged into the node itself), every unblocked child of such a node, and for a blocked child the end
of its blocker chain, wherever it sits (a blocker can sit under another blocked node: `vA2_min`,
`vA_min`, `vB_inv`). A node's children include those of the nodes merged into it, since a merge
leaves them on the absorbed node (`mrg_lateh_d1`). Blocked children are read with their blockers'
labels. A binding whose head atoms all fail makes the exit **invalid**, unless a head atom reads a
copy's own neighbourhood (an `∃`/`≥`/`≤` on a copy-bound variable, or a role or `≈` atom touching
one): that makes the exit **unvalidatable**. A blocker chain past the hop limit makes the exit
unvalidatable and skips this half. An invalid exit is not a wrong answer:
`late1_ctl` (no unsat class for `HermiT`, and none in rustdl) has invalid exits too, pinned by
`late1_ctl_is_invalid_but_right`.
This runs at every exit, blocks or not. A clause with no match plan makes every exit
**unvalidatable**, and the matching counts against the step budget. Cost, single-threaded user CPU,
median of 3: `galen` 11.2 s off, 13.6 s with #751's check, 15.8 s with both; `ore_ont_1734` 27.8,
39.2 and 47.1 s. Neither file gains an invalid exit. On `galen` (budget-truncated) one of three
runs with the check on returned one more entailed row (`Femur ⊑ BodySpace`, in the classified
reference), as a moved deadline cut can. The engine defect itself is filed separately.

On the fixtures above, every wrong answer has an exit counted invalid or unvalidatable. The check
takes `&self` and writes nothing: no union-find path halving, no matcher counters, no statistics
(`a_validation_leaves_the_engine_unchanged`). The default check above is what acts on the verdict.
