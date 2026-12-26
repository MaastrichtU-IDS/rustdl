# Stacked late delivery under wedge re-firing (#754, #661)

**Status:** Fixed at the defaults for the shapes below: `RUSTDL_WEDGE_EQUAL_PARENT_LABELS`
is on by default. Open for the shapes under *Remaining limitations*. The rest of this
section describes the behaviour with the guard off (`=0`), as reproduced on `06b9261`
with re-firing both off and on.

A `classify --json` run signals the miss only through the generic
`completeness_guaranteed: false`. To identify individual missed classes in
`wedge_block_validation.flagged_sat_classes`, enable `RUSTDL_WEDGE_BLOCK_VALIDATE=1`.
The `incomplete` field tracks resource limits and can vary with timing.
To retry those classes, use [the optional class recheck](wedge-trusted-sat-not-validated.md#optional-class-recheck-754-and-765)
with `RUSTDL_WEDGE_RECHECK_FLAGGED=1`.

The second delivery is lost at a **strict subset block**. Re-firing only helps
when a skipped generator becomes unblocked. Changing the default of
`RUSTDL_WEDGE_REFIRE_ALL` would leave this miss in place.

## Scoped parent equality

`RUSTDL_WEDGE_EQUAL_PARENT_LABELS` defaults on; `RUSTDL_WEDGE_REFIRE_ALL`
defaults off. The first flag narrows the original equality experiment.
The scan, witness recheck and read-only validator start with the usual
label inclusions and matching generating role. If the parents differ,
the guard applies two rules.

- Equal child labels require equal parent labels.
- When the blocker has extra labels, reject the block if a surplus class
  could deliver a missing fact already present on the older parent.
  Match a single generating edge in either direction under the role hierarchy.
  Check class premises against the blocker and the shared parent labels.
  For an indexed disjunction of named classes, a choice on the older parent matters
  only if the younger parent has no disjunct yet. An existential on the
  reverse edge can also deliver its filler when the same trigger imposes
  an unqualified maximum of one on a role that covers both the reverse
  edge and the witness role. The guard refuses reuse and
  leaves inference and branch selection to the normal rules.

When the child gains a surplus class, that class no longer distinguishes
the blocker. A cached negative decision must therefore be invalidated
even by a write to the child itself. The default subset rule keeps its
existing cache behaviour.

### Return rules covered

The guard still depends on the lowered clauses. Multi-edge joins and
indirect proofs of functionality remain outside this check. The [#794 review](https://github.com/MaastrichtU-IDS/rustdl/pull/794#issuecomment-7912394944)
reports four variants of the return rung `T2 ⊑ ∀k⁻.T1` with the same five
unsatisfiable classes under HermiT (`G2 P PM Q X`).

- `T2 ⊓ K1 ⊑ ∀k⁻.T1`
- `T2 ⊑ ∀k⁻.(T1 ⊔ Z)`
- `T2 ⊑ ∃k⁻.T1 ⊓ ≤1 k⁻`
- `K0 ⊓ ∃k.T2 ⊑ T1`

The CLI test `stacked_return_obligations_and_controls` reconstructs
these variants from `stacked.ofn`. The disjunctive example includes
`DisjointClasses(:K0 :Z)`. Without that constraint the parent may choose
`Z`, and HermiT finds all classes satisfiable. The test keeps that case
as a control. Run `scripts/check-wedge-754.py` with `--rewrites` to
compare eight return rules and their controls on four bases at five
depths, for 320 cases.

### Disjunctions without a surplus anchor on X

The ordinary non-Horn index uses the first class atom on X to filter
branch choices. That atom can be absent, belong to the parent or already
hold on both children. The scoped blocking check needs to find a surplus
child label wherever it occurs in the body. It now looks up candidate
rules by every body class, in both the base and query delta. The existing
matcher then checks the signed edge, the premises on their respective
endpoints and the alternatives already present on the actual parent.
Refusing a block leaves the disjunctive choice open.

With K0 disjoint from Z these rewrites of the same rung must recover
G2, P, PM, Q and X. Removing the disjointness makes every named class
satisfiable in each control.

- n2b uses `∃k.T2 ⊑ T1 ⊔ Z` with no class anchor on the parent.
- n2 uses `K0 ⊓ ∃k.T2 ⊑ T1 ⊔ Z` with the anchor on the parent.
- n1 and n1b use `T2 ⊓ K1 ⊑ ∀k⁻.(T1 ⊔ Z)` in both conjunct orders.

### A common bound on two signed roles

The witness role and reverse edge can be different subproperties of
one bounded role. In the stacked fixture, let k and witness both be
subproperties of bound. Replace the return rung by
`T2 ⊑ ∃witness⁻.T1 ⊓ ≤1 bound⁻`. Both neighbours count at the T2 node,
so the parent must carry T1. Reversing only the k inclusion breaks this
argument. HermiT finds all five empty classes in the first case and none
in the reversed control.

### Remaining limitations

The guard checks one generating edge. It does not cover joins across
multiple edges.

The reverse witness check requires the same trigger for generation
and the unqualified maximum. It does not cover a superclass bound
(`Mx ⊑ ≤1 k⁻`), `InverseFunctionalObjectProperty(:k)` or a qualified
bound (`≤1 k⁻.K`).

With both flags on, `g363n-case-00292` and `g363u-case-00604` timed out
at 120 seconds in the review net before the #808 safeguard. Generating
a witness can enrich a node after the blocking scan. The next node can
then have the same labels as older nodes but a less informative parent.

### Recursive growth safeguard (#808)

Count a failed scan once if it refused at least one equal child because
the current parent's labels were a strict subset of the older parent's.
A successful scan costs nothing, regardless of earlier refusals. Cache
hits, shadow scans and validation also cost nothing. The count survives
branch restoration and resets for a fresh decision.

Let N be the number of logical clauses, including the query delta. The
next Horn event yields `Stalled` for fallback only when the graph has
more than N nodes and at least `max(128, N)` scans have failed this way.
The node condition protects finite searches such as SIO. The minimum
allows small recursive cases to make progress. This work limit can still
interrupt a finite search. It neither proves divergence nor relaxes a block.

The original #810 comparison counter could consume 128 units in a single
wide scan. On `ore_ont_15108`, review found 434 additional stalls and
a timeout beyond 600 seconds with a 1000 ms pair budget. Counting scans
alone at a fixed 128 still lost 434 trusted results locally. With the
cutoff disabled, a trace reached 256 refused scans within one decision
on a pool of over 4,100 clauses. This motivated scaling by clause count.

Guard-on release runs against #807 (`58e774b`), one Rayon thread,
re-firing off, alternating binaries. Times are median CPU seconds on
the same Linux host. The 15108 input was the ORE 2015 sample file and
10908 was converted to functional syntax with ROBOT 1.9.8.

| Input | Pair timeout | Runs per build | #807 | Revised #810 |
|---|---|---:|---:|---:|
| ore_ont_15108 | default | 3 | 3.353 | 3.360 |
| ore_ont_15108 | 1000 ms | 3 | 3.192 | 3.244 |
| ore-10908-sroiq | default | 7 | 0.654 | 0.672 |
| ore-10908-sroiq | 1000 ms | 7 | 0.664 | 0.641 |

Parsed JSON matched across both builds and budgets for each input.
All runs reported `incomplete: false`. This comparison checks for
regressions against #807 and does not establish logical completeness.

The finite regression builds 131 clauses and 131 nodes. It checks that
a scan across 128 older candidates costs one unit and that pending Horn
consequences still fire at the node boundary. Adding one node checks
both sides of the scaled allowance.

The review measured 7.78 versus 7.14 CPU seconds on galen with the guard
enabled (about 9% above base).

### Default-on measurement (2026-12-23)

Guard on against guard off on `01843433` (after the #816 cost fixes), one
thread, 60 s wall cap, the 1,920-file ORE 2015 sample.

- All 1,768 files that both arms finish have identical content. The release
  verdict gate passes, and the MISSED net has 0 MISSED and 0 FP on both arms.
- Total CPU is 2.4% lower with the guard; the median ratio is 1.000. galen goes
  from 13.1 to 8.8 CPU-s, is no longer `incomplete`, and gains `Femur ⊑ BodySpace`,
  which Konclude confirms.
- On the 75 review fixtures (wedge_refire, #807, #814), HermiT matches rise from
  31 to 64. The 11 left are the limitations listed above.

Known costs of the default: `ore_ont_6020` takes 10.3 instead of 5.7 CPU-s and
`ore_ont_9890` 14.5 instead of 8.8. `ore_ont_8460` becomes `incomplete` with the same
answers (four pairs reach the 5 ms pair timeout). `ore_ont_8911` peaks at 270 MB
instead of 104 MB and now sets `relies_on_trusted_consistency`.

### Consistency verification

The consistency check still considers ordinary subset candidates on
the finished graph, even if the scoped rule refused them during
generation. Otherwise a stricter rule can silently remove a reason
to ask the main tableau to verify a wedge SAT. This happened on ORE
10874, 16535, 3313 and 5184. The extra candidates have unequal parent
labels, so the first such candidate immediately triggers verification.
The check uses the existing deadline. A give-up retains the trust flag.

A final scan alone misses transient obligations. In `pair2_abox_ctl`,
one T-successor has already chosen a disjunct that sends B back to
its parent. The other has not. The guard refuses to reuse the first
successor. Once the second branch catches up, the final graph no
longer exposes that difference.

If a blocking scan encounters a possible backwards obligation and finds
no blocker, remember the need for verification for this decision.
The signal survives backtracking conservatively and resets on the next
decision. Diagnostic scans do not set it. It requests the same bounded
main-tableau check and cannot authorize a block or establish consistency.

### Generation order under the guard

Two ORE inputs exposed different ways to expand a path before the
labels needed for blocking arrive. In the first scoped prototype,
`ore_ont_541.owl` exceeded 90 seconds only with re-firing enabled.
Its pool has no nominals, so generators fired immediately while label
events were still queued. Re-firing repeatedly revisited the expanding
graph. With the guard on, the existing generate-last queue now applies
to these pools too, subject to the same merge and re-match safeguards.

The same scheduling change recovers the 13 single-delivery fixtures in
the review with re-firing off. Removing the equal-child rule still leaves
43/43 passing. The unit test
`scoped_parent_guard_distinguishes_unrelated_roles_and_equal_children`
isolates the blocking decision from scheduling. An unrelated role permits
a strict subset block, but equal children require equal parents.

On `ore_ont_12698.owl`, generation was already deferred. The same
four successors kept appearing one level deeper. Generating the next
step first kept the parent one delivery behind an earlier blocker.
The queue now processes nominal targets first, then ordinary requests,
then existential requests that repeat the incoming signed role and
target a class already on the source. It keeps FIFO order within each
priority and rechecks every request when drained. The priority changes
neither the blocking predicate nor the conditions for reporting SAT.

The regression `scoped_blocking_drains_sibling_delivery_before_repeating`
models this with four clauses. A generates an r-successor in A and an
s-successor in B. B sends C back over s, and C sends D back over r.
Processing the side branch before repeating r lets the parent receive
D in time. Restoring ordinary priority for the repeated step exhausts
the test's 512-event budget.

With the guard enabled and the other defaults unchanged, both ORE
inputs now complete with re-firing off and on. To reproduce, use one
Rayon thread and `classify --json --pair-timeout-ms 1000`. Both settings
match HermiT on all 43 fixtures below and validate all 4,305 SAT exits,
including the satisfiable `late1_ctl` control. This evidence does not
establish soundness or termination on arbitrary inputs. Keep both
experimental flags off in ordinary use.

Run `python3 scripts/check-wedge-754.py BASE HEAD robot.jar` with release
binaries from main and this branch. Each output row gives the fixture,
re-firing bit, arm and outcome. Rows marked `exits` report the total,
validated and invalid SAT exits. The script compares complete JSON for
the unset and explicit-off arms against the base, and uses a three-second
wall limit per classification. The scan arm disables both blocking caches.

## Reproduce

From the repository root, using the CLI built from `06b9261` and HermiT
1.4.5.456 in ROBOT v1.9.11, run

```sh
f=crates/owl-dl-cli/tests/fixtures/wedge_refire/stacked.ofn
rustdl classify --json "$f"
RUSTDL_WEDGE_REFIRE_ALL=1 RUSTDL_WEDGE_BLOCK_VALIDATE=1 \
  rustdl classify --json --pair-timeout-ms 1000 "$f"
java -cp robot.jar org.semanticweb.HermiT.cli.CommandLine -U "$PWD/$f"
```

HermiT reports G2, P, PM, Q and X unsatisfiable. RustDL finds G2.
The validator reports four invalid exits and flags P, PM, Q and X.
The run completed with `incomplete=false` and `completeness_guaranteed=false`.

## Where the copy fails

The fixture replaces the direct U0 → ∃r.W in `vA_min` with a four-edge k
ladder. Each U0 generates K0, then K1, K2 and K3. K3 sends T3 to its
parent. T3 sends T2 back, T2 sends T1 back and T1 sends T0 back.
T0 entails Late2, which generates the original r-successor W.
Every model of the new axioms therefore satisfies the original demand.

On the traced run, K1 at node 80 blocked on node 41. Their label sets
were {K1} and {K1,T2}. The corresponding parents 79 and 40 carried
{K0} and {K0,T1}. Both subset tests pass. Reading the blocker at
the new parent violates `T2 ⊑ ∀k⁻.T1`. The validator detected exactly
this clause in check B (blocker as centre) on all four invalid exits.
Node numbers are diagnostic and can change with ordering.

## Controlled comparisons

The [independent review](https://github.com/MaastrichtU-IDS/rustdl/pull/794#issuecomment-7912394944)
checked 152 HermiT-adjudicated canaries. On the same files (fixture
commit `6da694d`), the extended guard matched 152/152 at both re-firing
settings. With the guard off, 100 matched without re-firing and 124 with it.
The 36 cases below are separate reconstructions.

`three_rewritten_returns_match_hermit` replaces three successive return
rules in `stacked.ofn` with the original review variants. It includes
both disjunctive versions. One makes Z empty and the other only excludes
Z from the relevant parents. Only the first adds Z to the unsatisfiable set.

For each of `vA_min`, `vB_inv`,
`late1_enc` and `advR`, replace the U0 demand as above, preserving its
original role direction. Vary the number of k edges from 1 through 9,
starting the return at the last K node. HermiT gave the same five
unsatisfiable classes on all 36. With stock re-firing, lengths 1 and 2
passed on all four bases. Every longer ladder missed four classes.

For the diagnostic edits below, disable both `RUSTDL_WEDGE_BLOCK_WITNESS`
and `RUSTDL_WEDGE_BLOCK_MEMO` with `=0` so every decision uses the scan.
Apply each change separately in `owl-dl-tableau/src/hyper.rs`, with
re-firing enabled unless indicated. No experiment switches ship here.

| Intervention | Exact matches out of 36 |
|---|---:|
| Unchanged scan with caches off | 8 |
| In reseed_pass replace push_node_events(n) with seed_worklist_from_graph() for every wake | 8 |
| Refuse merged-away candidates in blocked_scan_with | 8 |
| Require equal parent labels in the pair scan | 36 |
| Require equal child labels in the pair scan | 36 |
| Require equal parent labels, re-firing off | 36 |

The full replay control only changes what happens after a wake. It
does not rule out a separate two-hop wake-up defect elsewhere. For
this family the validator and the equality controls point to #661.
Keep re-firing opt-in. Before considering a stronger blocking rule,
measure its effect on cyclic inputs, termination and cost, and keep
the scan, cached witness and validator consistent.
