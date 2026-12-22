# Stacked late delivery under wedge re-firing (#754, #661)

**Status:** Open. Reproduced on `06b9261` with re-firing both off and on.

A default `classify --json` run signals the miss only through the generic
`completeness_guaranteed: false`. To identify individual missed classes in
`wedge_block_validation.flagged_sat_classes`, enable `RUSTDL_WEDGE_BLOCK_VALIDATE=1`.
The `incomplete` field tracks resource limits and can vary with timing.

The second delivery is lost at a **strict subset block**. Re-firing only helps
when a skipped generator becomes unblocked. Changing the default of
`RUSTDL_WEDGE_REFIRE_ALL` would leave this miss in place.

## Experimental scoped parent equality

Both `RUSTDL_WEDGE_EQUAL_PARENT_LABELS` and `RUSTDL_WEDGE_REFIRE_ALL`
default off. The first flag now narrows the original equality experiment.
The scan, witness recheck and read-only validator start with the usual
label inclusions and matching generating role. If the parents differ,
the guard applies two rules.

- Equal child labels require equal parent labels.
- When the blocker has extra labels, reject the block if a surplus class
  would send a missing fact to the parent over the generating edge.
  The following checks only refuse a block. They never add a fact or
  select a disjunct.

For a rule with one role atom, match its direction using the role
hierarchy. Evaluate class premises on the copied child (the blocker)
and the actual parent. At least one child premise must use a surplus
label. If all head alternatives are classes on the parent, check whether
the blocker's parent satisfies one while the actual parent satisfies none.
A separate index by body class finds these disjunctions without putting
them in Horn event dispatch.

For two rules with the same single class premise C, check whether C
requires both an existential witness in D and an unqualified maximum of
one. The witness role and the reverse generating edge must both fall under
the bounded role. Then the existing parent and witness must coincide.
Reject the block when the blocker's parent has D but the actual parent
lacks it. The two rules may come from different clause indexes.

When the child gains a surplus class, that class no longer distinguishes
the blocker. A cached negative decision must therefore be invalidated
even by a write to the child itself. The default subset rule keeps its
existing cache behaviour.

### Stacked return rules

The [#794 review](https://github.com/MaastrichtU-IDS/rustdl/pull/794#issuecomment-7912394944)
reported four variants of the rung `T2 ⊑ ∀k⁻.T1`. The test
`scoped_guard_handles_stacked_returns` rewrites `stacked.ofn` and compares
the exact set of unsatisfiable classes with HermiT. With the guard on,
all four variants give `G2 P PM Q X` and all four controls give the empty
set. The test crosses re-firing on and off with both blocking caches on
and off. Each run also checks consistency and zero invalid exits.

| Return rule | Control |
|---|---|
| T2 ⊓ K1 ⊑ ∀k⁻.T1 | Replace K1 by K0 |
| K0 ⊓ ∃k.T2 ⊑ T1 | Use T2 ⊑ ∀k.T1, reversing the original return direction |
| T2 ⊑ ∀k⁻.(T1 ⊔ Z), with fresh Z disjoint from K0 | Remove the disjointness |
| T2 ⊑ ∃k⁻.T1 ⊓ ≤1 k⁻ | Raise the bound to two |

These checks cover the stated clause shapes. They do not establish a
general model construction for subset blocking. Rules involving multiple
edges, mixed heads or qualified bounds need separate arguments.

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

If a blocking scan encounters a direct backwards obligation and finds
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
checked the review host's 152 HermiT-adjudicated canaries. The guard
matched 152/152, compared with 100–124 with it off. The host also holds
the original variants. The 36 cases below are separate reconstructions.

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
