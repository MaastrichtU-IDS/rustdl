# `xsd:dateTime`: one instant at two timezone offsets, one value or two? (open lead)

**Status:** open, not adjudicated. Found in the #741 review (#722 PR4), 2026-12-16. Not a known
wrong answer: the two readings below disagree, and the question is which one OWL 2 means.

## The disagreement

rustdl counts a timezone-less `xsd:dateTime` point range as one value. It does not decide
timezoned dateTimes at all: those axioms drop, signalled in `dropped` (`unsupported data
range`). HermiT 1.4.5 reads the instant written at different offsets as distinct values:

| input | HermiT | rustdl (main `b762320b` and #741 alike) |
|---|---|---|
| `≥2 p.dateTime[t, t]`, `t = 2020-01-01T00:00:00` (no timezone) | satisfiable | **unsatisfiable**, `dropped {}` |
| the same with `t = …T00:00:00Z` | satisfiable | dropped (signalled) |
| `i : ≤1 p.dateTime[Z-point]`, `p(i, "…T00:00:00Z")`, `p(i, "…T01:00:00+01:00")` | inconsistent | dropped (signalled) |

Only the first row is a decided disagreement. If HermiT's reading holds there (a timezone-less
point admits more than one value, presumably the timezoned values it cannot order against),
it is an **unsound positive in rustdl**: a false unsat, unsignalled. If rustdl's reading holds,
HermiT is wrong. It predates #741.

## Where to look

OWL 2 Structural Specification §4.7 (Time Instants) defines the value space of `xsd:dateTime`.
The manager's reading of it is that the values are time-line instants, which favours rustdl.
That has not been checked clause by clause, and XSD 1.1's value space also carries the
timezone offset. Settle it from the text before changing either the reasoner or a test.

## What depends on it

- `data_intersection_lowering.rs::a_dense_point_intersection_under_a_count_and_a_complement`
  asserts the dateTime point's `≥1` (sat) and its complement checks (HermiT agrees), but not
  its `≥2`, so it pins neither reading.
- Records: `~/rustdl/sweeps/assurance/722/pr4/i742/hermit-ctl.out` (`dtz-*`) and
  `hermit-ctl2.out` (`dt-*`); rustdl's answers above are `consistent --json` on the `ctl2` files.
