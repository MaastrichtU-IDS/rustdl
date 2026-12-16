# `xsd:dateTime`: values at different timezone offsets, and timezone-less points

**Status:** no rustdl wrong answer known. Found in the #741 review (#722 PR4), 2026-12-16;
read against the OWL 2 Structural Specification, §4.7 (W3C Recommendation, 11 December 2012).
One HermiT answer below looks like a HermiT defect: candidate entry H6 in
[`docs/assurance/oracle-defects.md`](../assurance/oracle-defects.md).

## What §4.7 says

- **One instant at two offsets is two data values.** §4.7 calls such values "equal, but not
  identical", and its own example makes a `FunctionalDataProperty` inconsistent with
  `…T04:00:00-05:00` and `…T10:00:00+01:00`. Equal values pass a facet comparison; but as data
  values they are distinct, so they count twice.
- **A value with an offset never equals a timezone-less one.** §4.7: "T1 is not equal to T2"
  for `T1` with an offset and `T2` without. It orders them by widening the timezone-less `T2` to
  `T2low` (`T2` at +14:00) and `T2high` (`T2` at −14:00): `T1 < T2` if `T1 < T2low`, and
  `T1 > T2` if `T1 > T2high`.

## The cases

| input | HermiT 1.4.5 | rustdl (main `b762320b` and #741 alike) | §4.7 |
|---|---|---|---|
| `i : ≤1 p.dateTime[Z-point]`, `p(i, "…T00:00:00Z")`, `p(i, "…T01:00:00+01:00")` | inconsistent | dropped (signalled: `unsupported data range`) | inconsistent: two values. HermiT is right; rustdl does not decide it |
| `≥2 p.dateTime[t, t]`, `t = …T00:00:00Z` | satisfiable | dropped (signalled) | satisfiable: every offset form of that instant lies in the range |
| `≥2 p.dateTime[t, t]`, `t = 2020-01-01T00:00:00` (no timezone) | satisfiable | **unsatisfiable**, `dropped {}` | unsatisfiable, by the inference below. rustdl is right; HermiT's answer looks like a HermiT defect |

**The timezone-less point.** Take a value `T1` with an offset. It is not equal to `t`
("T1 is not equal to T2"). If `T1 < tlow` it is below `t`, and fails `minInclusive t`; if
`T1 > thigh` it is above `t`, and fails `maxInclusive t`; inside the 28-hour window it is
incomparable with `t`, and fails both. So no offset value lies in `[t, t]`, which holds
exactly the timezone-less `t`: one value, and `≥2` is unsat.

**Caveat:** that among timezone-less values the order is the plain one, so that `[t, t]`
holds only `t` itself, is an inference. §4.7 does not spell out comparisons between two
timezone-less values. The answer rests on that reading.

## What depends on it

- rustdl drops every timezoned dateTime, with the drop signalled, so neither offset row is a
  silent answer. Deciding them later must count the instant at two offsets as two values.
- `data_intersection_lowering.rs::a_dense_point_intersection_under_a_count_and_a_complement`
  asserts the dateTime point's `≥1` (sat) and its complement checks, not its `≥2`. No new
  assertion is added.
- Records: `~/rustdl/sweeps/assurance/722/pr4/i742/hermit-ctl.out` (`dtz-*`) and
  `hermit-ctl2.out` (`dt-*`); rustdl's answers are `consistent --json` on the `ctl2` files.
