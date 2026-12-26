# A shortcut answer on an inconsistent `TBox`-only KB carries no inconsistency signal (#457)

**Status: a documented gap, by decision (Michel, 2026-11-06, #457 residual 2).** The answers are
correct; only the signal is missing. It is not a false positive.

## What happens

On a KB with no individual (no class assertion, no object-property assertion, positive or
negative, no same-individual or different-individuals assertion, and no nominal; a
data-property assertion alone does not count), the query surfaces `sat`, `subclass`,
`explain`, `prove`, `sat-expr`, `subclass-expr` and the library and Python equivalents check
consistency only after a positive answer, in one of two ways. Which one depends on how the
answer was found:

- **The prepared route** (the main tableau answered, so the query already built a prepared
  ontology). Since #457, the bounded main-tableau consistency check runs here
  (`RUSTDL_QUERY_NO_SEED_TAIL`, default on), up to `RUSTDL_CONSISTENCY_FALLBACK_MS`, once per
  prepared ontology. A proof of inconsistency makes the query error `Inconsistent` (exit 1). A
  check that is cut sets `consistency_undetermined` (and prints the stderr warning). Since #493,
  a check whose probe **stalled** (a likely reasoner bug, #449) also sets the result's
  `no_verdict`, adds the "likely a reasoner bug" note and exits 3; the answer stands.
- **The light route** (the answer is told, comes from the EL saturation closure, or is proved
  by the H4 query wedge under `RUSTDL_QUERY_WEDGE_MS`). No check runs: the consistency wedge
  has no individual to seed it, and the main-tableau check would first have to prepare the
  KB. The answer is printed with no error and no warning, even when the KB is inconsistent.

On an inconsistent KB every subsumption holds and every class is unsatisfiable, so a light-route
`yes` (or `unsatisfiable`) is still correct. What is lost is the signal that the KB itself is
broken, which HermiT (it throws `InconsistentOntologyException` on every query) and Konclude
(it reports the inconsistency with the answer) both give.

## Examples

Both fixtures are in `crates/owl-dl-cli/tests/fixtures/` and have no individuals.

| Fixture | Query | Route | Result |
|---|---|---|---|
| `query_wedge_hang_457.ofn` | `subclass C0 C1` | light when the query wedge finishes its proof (#880) | `yes`, exit 0, no warning |
| `query_wedge_hang_457.ofn` | `subclass C0 C6` | light (told) | `yes`, exit 0, no warning |
| `query_wedge_hang_457.ofn` | `sat C0`, `sat C2` | prepared | ontology is inconsistent, exit 1 |
| `query_prepared_457.ofn` | `subclass C0 C1`, `explain C0 C1` | prepared | ontology is inconsistent, exit 1 |
| `query_prepared_457.ofn` | `prove --json` for `C0 ⊑ C1` | prepared | `entailed` and `kb_inconsistent` both true, exit 0 |

The original eight axioms were shrunk from generated case 438, inconsistent per Konclude
and HermiT. A C0 instance needs an r0 successor with an r3 self-loop. Since C0 implies C6,
every element satisfies C6 or ¬C0. The loop therefore makes its source a member of C6 by
the axiom about r3 and all r2 successors. But C6 allows no incoming r3 edge from C6.
Thus C0 and its equivalent C6 are empty. With C6 empty, every element satisfies the
zero bound defining C6, contradicting the nonempty domain.

Since #880 the query wedge can close the branch on that self-loop at the parent scan
limit. If the wedge budget expires first, the main tableau answers and the prepared
route reports the inconsistency. The light-route regression allows extra time for
debug builds. The separate deadline fixture `query_wedge_deadline_457.ofn` adds four
independent choices per node to keep the wedge busy through its default budget.

In `query_prepared_457.ofn` every element belongs to P and has an r successor in P.
The last axiom forbids a four-step r path to P. The query wedge blocks before the
fourth step and returns no proof even with its deadline disabled. The main tableau
finds the contradiction, exercising the prepared check independently of timing.

## How often

The gap is not an edge case. On the 39 generated `TBox`-only cases that are inconsistent per the
oracle (the per-query laws, R7.5), the prepared-route check turned 204 of the 1,622 silent answers
into the `Inconsistent` error: 152 `sat`, 49 `subclass` and 3 `explain`, on 38 of the 39 cases.
The other 1,418 silent answers come from the light route, and every one of the 39 cases still has
at least one. On an inconsistent KB the EL closure often finds the queried classes unsatisfiable,
which answers the query before the tableau runs.

## Why the light route does not check

Option A of #457 ran the same check on the light route too, preparing the KB when the query had
not. It was measured on the ORE pool's 244 `TBox`-only non-EL ontologies, with 727 positive
`subclass` calls:
- it found no inconsistency;
- it added 81% CPU;
- the check gave up at its 10 s budget on 30 of 183 ontologies, which turned clean answers into
  `consistency_undetermined` ones at tens of seconds each, because preparing the KB has no
  deadline.

On the prepared route the KB is already prepared, so only the bounded check is paid. The
measurements of options A and A″ are in the pull request that shipped A″ (for #457).

## How to get the signal

- `rustdl consistent file.ofn` decides the KB's consistency directly (or `classify`, whose
  `consistent` field does).
- In the library, call the consistency check before trusting a positive answer on a KB with no
  individuals.

## How a fix would look

Run the check on the light route only when it is cheap: for example, with a deadline on the
prepare, or only for a KB small enough that preparing it is bounded. It must not reintroduce
option A's flag rate. The tests that pin this gap are named for it (`…_light_route_gap…`), and
should be flipped, not deleted.

## Not covered by #493's stall signal

The light route's own main-tableau check is opt-in (`RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1`, and
only on a KB with individuals). `sat`, `subclass`, `explain`, `sat-expr` and `subclass-expr` report
its stall like the prepared route's. Two kinds of caller keep only `consistency_undetermined`, with
no `no_verdict` and no note:
- the property materializers (`materialize_*_property_assertions`, the sub-property axioms);
- the property-disjointness queries.

Since #739 both take the light route only with `RUSTDL_PROPERTY_CONSISTENCY=0` (or `=report`).
By default they run `property-hierarchy`'s bounded consistency decision, on a KB with no
individual too, and an empty answer too. **The default route has the same gap:** the decision
(`decide_converted`) maps a stall (`Err` or `NoVerdict` from the consistency check) to
`consistency_undetermined` alone, with no `no_verdict` and no note, as it does a budget
give-up. `property-hierarchy` shares it. The same test pins both routes.

`prove` uses the light check only for a witnessed inconsistency and never reports "undetermined",
so a stall there changes nothing it prints. A test pins the gap
(`a_stall_in_the_light_lazy_tail_is_not_reported`), so a later fix flips it.
