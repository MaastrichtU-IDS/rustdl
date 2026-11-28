# A data enumeration is not split into its points, and a zero at a bound gets no edge (#556 residuals)

**Status:** open, and signalled since #589. Both are sound misses. Before #589 the first read `completeness_guaranteed: true` (the D10 shape); now every surface reports `data_case_split_risk: true` and voids its guarantee (condition 12, see "Signal" below). The entailments themselves are still missed.

#556 seeds told `DKey ⊑ DKey` edges between the range bucket and the enumeration bucket of one datatype: `enumeration ⊑ range` and `range ⊑ enumeration`. Two shapes remain out of reach.

## 1. Reasoning by cases over an enumeration

```
ClassAssertion(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) :a)
NegativeDataPropertyAssertion(:d :a "1"^^xsd:integer)
NegativeDataPropertyAssertion(:d :a "2"^^xsd:integer)
```

HermiT and Konclude say inconsistent; rustdl says consistent. The `TBox` form is the same: `C ⊑ ∃d.{1,2}`, `∃d.{1} ⊑ E`, `∃d.{2} ⊑ E` entail `C ⊑ E`, which rustdl misses.

The entailment needs `{1,2} ⊑ {1} ⊔ {2}`, a disjunction, and no `DKey ⊑ DKey` edge can express that. The `TBox` form reads `completeness_guaranteed: true` with nothing dropped, on main as on #556. The same happens inside the range bucket alone, with `int[1,2]` in place of `{1,2}` (HermiT derives it).

**Possible fix (not done).** Emit `DKey(S) ⊑ ⊔ DKey(point v)` for an enumeration whose members all have point keys. This is a disjunctive axiom, so it takes such ontologies out of the EL fragment, and it needs its own measurement on the 7 ORE files with numeric enumerations. Failing that, the fragment gate should refuse to certify a multi-member enumeration that shares a role with point keys.

Pinned (`#[ignore]`d, asserting the right answer): `excluding_every_member_of_a_multi_member_enumeration` in `crates/owl-dl-reasoner/tests/dkey_range_oneof_subsumption.rs`.

## 2. A zero at an IEEE range bound

```
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("0.0"^^xsd:double)))
SubClassOf(DataHasValue(:d "0.0"^^xsd:double) :E)
```

HermiT and Konclude derive `C ⊑ E`; rustdl does not.

The `xsd:float` / `xsd:double` buckets collapse `-0` and `+0` (`OrdF64::new`). That is safe for disjointness, but an edge resting on it could claim `{-0} ⊑ {+0}`, and HermiT keeps the two apart (Konclude does not). So #556 gives a zero member an edge only when zero is strictly inside the range, and gives a zero point no `range ⊑ enumeration` edge.

Pinned (`#[ignore]`d): `an_enumerated_zero_against_a_zero_point` in the same file.

The range bucket alone already derives `hasValue(d, -0.0) ⊑ hasValue(d, +0.0)` on main (HermiT: no; Konclude: yes). That is a separate question about signed zero, recorded for an issue.

## Signal (#589)

Both shapes, and the wider family they belong to, now set `data_case_split_risk`
(`owl_dl_core::convert::data_case_split_risk`): a data key that is not a single value meets
another key of its value space without a seeded `⊑` edge into it. The family, from the #589
plan review (probes in `~/rustdl/sweeps/wB/589/fable/`):

- a range or enumeration covered by others: `{1,2}` by its points, `int[1,10]` by `[1,5]` and
  `[6,10]`, an integer range by decimal ranges, two overlapping decimal ranges, `xsd:integer`
  by `≤0` and `≥1`, `xsd:boolean` and a string enumeration by their values, two adjacent float
  points;
- a range narrowing a filler: `Range(d, [9,20])` with `∃d.[1,10]`, or
  `Range(d, nonNegativeInteger)` with `∃d.(≤1)`, and the points of the intersection;
- an unrelated superset key does not clear the flag (`t_superkey`), and a zero point counts as
  two values (section 2);
- an empty key (`int[5,1]`, `decimal(1.0, 1.0]`, float bounds with no `f32` between them),
  which needs no split but is an atom to the engines, so `C ⊑ ∃d.int[5,1]` left `C`
  satisfiable (Fable review of #589; pre-existing on main);
- a plain string against bare `rdf:langString`, which `HermiT` and Konclude read as holding it
  (no `str ⊑ lang` edge is seeded).

The detector is coarse (role- and polarity-blind), so it also flags shapes that entail nothing,
such as a cover on another property (`t_otherprop`). On the 1,920-file ORE pool (2026-11-28, through `unlowered`; 25 files cut at
90 s, 8 rejected) it flags 424 files, but only 2 of the 944 the classify fast-path gate admits
(`ore_ont_11949`, `ore_ont_15635`) and 1 of the 911 realize admits, so the certificates it
costs are few.

## Step 2 deferred on ORE evidence (2026-11-28)

Step 2 (making these answers right) is deferred. On the 98 flagged ORE files with a `HermiT`
closure it would rescue nothing: none of them misses a row through a case split.

- 133 of the 424 flagged files have both a rustdl and an oracle closure (Konclude ∪ HermiT, the
  #588-era MISSED net). 132 of them have zero missed and zero extra rows. The one exception,
  `ore_ont_15682`, misses 12 rows through a dropped `DataIntersectionOf`, which is signalled and
  is not a case split (`datatype-definition-data-intersection-dropped.md`).
- The two classify-certified files the flag costs (`ore_ont_11949`, `ore_ont_15635`) have no
  data restriction class expression at all: only ranges, domains and asserted literals, so no
  class-level case split is expressible there. The flag is an over-flag on them. 11949 matches
  Konclude and HermiT; 15635's classify was already uncertified (`consistency_undetermined`).
- Every route (EL fast path, tableau, wedge) answers "no" on the ~23 case-split probe shapes,
  so a case-split miss would show as a miss on every surface. None of the 40 sampled misses of
  the August MISSED net is one.

Caveats on that evidence:

- 291 of the 424 flagged files (69%) are not in the net, so they are unmeasured.
- Only 98 of the 133 have a `HermiT` closure. The other 35 are compared against Konclude only,
  which is weak evidence here: Konclude reports none of `ore_ont_15682`'s 12 data-derived rows.
- The comparison is by rows only, not unsat classes or equivalence groups.
- The net predates #632, #635 and #636.

The shapes are pinned as `#[ignore]`d sentinels asserting `HermiT`'s answers
(`crates/owl-dl-reasoner/tests/dkey_case_split_sentinels.rs`: 24 tests, all failing today by
design, plus one guard). One that starts passing is a finding. Four of the 24 need less than a
split: the three empty ranges need an emptiness check, and `whole_decimals_past_i64` needs a
subset edge past `i64` (#641). The guard, `lg_top2_is_not_derived`, pins the RDF 1.1 answer
where `HermiT` and Konclude differ. The signal assertions are in `dkey_case_split_signal.rs`. Plan and review:
`~/rustdl/sweeps/bugfix/589/step2/plan.md`.

**Not done (deferred):** stating the split as a told disjunction
(`DKey(K) ⊑ DKey(K₁) ⊔ … ⊔ DKey(Kₙ)`). It answers right where it applies (hand-checked on the
plan review's `s2_*` probes), but it does not cover the range-intersection shape, takes the
ontology off the saturation fast path, and needs an arity cap. The in-EL intersection axiom for
range narrowing (`DKey[1,5] ⊓ DKey[5,10] ⊑ DKey[5,5]`, `s2_range_inter_horn`) is the better
first completeness step.

