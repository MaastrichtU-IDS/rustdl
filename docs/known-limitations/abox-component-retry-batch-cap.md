# The `ABox` component retry is skipped above 32 batches, even when a batch would decide quickly

**Status: a documented gap, by decision (rustdl-manager on Fable's review of #717,
2026-12-13).** It is a sound, signalled give-up, not a wrong answer. No default-path loss is
known.

## What happens

When `consistent` gives up on the whole ontology, the #182 component retry re-checks the `ABox`
in batches of connected components (see `abox_components_inconsistent` in
`crates/owl-dl-reasoner/src/lib.rs`). Since #717 it is skipped outright when there are more
than `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES` batches (default 32). It used to be skipped when
the whole ontology's preparation time × the batch count exceeded the retry's 60 s budget.

So an input with more than 32 batches, cheap preparation, and a batch that would decide
quickly lost the retry's answer: the old gate ran the retry and the batch found the clash; now
the answer stays `consistent (incomplete)` (`unknown`, exit 3; `"incomplete": true` in
`--json`).

## Demo

The #182 reproducer (`crates/owl-dl-reasoner/tests/fixtures/issue182/reproducer.ofn`) plus
2,200 disconnected `ObjectPropertyAssertion(<http://example.org/p> <…padNa> <…padNb>)`: 36
batches. With `RUSTDL_CONSISTENCY_FALLBACK_MS=0 RUSTDL_CONSISTENCY_COMPONENT_BATCH_MS=10000`:

| binary | answer |
|---|---|
| main 6e576f59 | `inconsistent` (batch 1 of 36 decides in ~270 ms) |
| #717 | `unknown`, exit 3 (`component retry skipped — 36 batches exceed 32`) |
| #717 with `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES=36` | `inconsistent` |

At the defaults the wedge decides this file (`inconsistent` on both binaries), so the
retry is never reached. Fable found no input that loses an answer at the defaults, and the
150-file ORE census in #717 found none either (of the 17 sampled files the cap drops, none
reaches the retry at the default budget).

## The knob

Raise `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES` (`0` skips every retry). The retry stays
capped in time by `RUSTDL_CONSISTENCY_COMPONENTS_MS` (60 s).

## Not done, by decision

A variant that runs over-cap inputs anyway and stops at the first batch that returns no verdict
(`Ok(None)`) would recover this class. It would cost about 10 s on `ore_ont_5548`, whose first
batch stalls for its whole cap, for a class not seen at the defaults.
