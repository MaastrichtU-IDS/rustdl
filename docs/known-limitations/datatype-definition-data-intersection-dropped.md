# `DatatypeDefinition` over a `DataIntersectionOf` is dropped (a signalled miss on `ore_ont_15682`) — resolved by #723

**Date:** 2026-11-28 · **Status:** fixed on `main` by #723 (definition substitution), re-verified 2026-12-16 (below) ·
**Severity:** a sound miss; every surface reports the drop

## Shape

`ore_ont_15682` (an ORE copy of the W3C wine ontology) names its value ranges with
`DatatypeDefinition`s over a `DataIntersectionOf` of two double facets, and uses those
names in class definitions:

```
DatatypeDefinition(:HighPriceForWine
    DataIntersectionOf(DatatypeRestriction(xsd:double xsd:maxInclusive "10000.0"^^xsd:double)
                       DatatypeRestriction(xsd:double xsd:minInclusive "0.0"^^xsd:double)))
DatatypeDefinition(:LowPriceForWine  …the same intersection…)
EquivalentClasses(:HighPriceWine DataSomeValuesFrom(:hasPrice :HighPriceForWine))
EquivalentClasses(:LowPriceWine  DataSomeValuesFrom(:hasPrice :LowPriceForWine))
```

Three of the price datatypes (and three of the UWS-score ones) are defined by the same
intersection, so `HermiT` derives `HighPriceWine ≡ LowPriceWine ≡ MediumPriceWine` (and the
same for the UWS classes): 12 rows in all. Konclude reports none of them.

## What rustdl does

Conversion drops the data range it cannot lower and says so (main `dc543a7f`, after #639,
`classify --json`):

```
"dropped": {"DatatypeDefinition: unsupported data range": 23,
            "EquivalentClasses: unsupported data range": 7,
            "SubClassOf: unsupported data range": 9},
"completeness_guaranteed": false,
"data_case_split_risk": true
```

The 12 rows are missing, and no completeness is claimed. It is the only missed row in the
full-closure diff of the #589 flagged files (132 of 133 files with an oracle closure miss
nothing), and it is **not** a data case split (#589): the fix is to lower
`DataIntersectionOf` (and `DatatypeDefinition` naming it) to the intersection key of its
operands, a single `DKey` that the existing seeding then relates. That lowering would also be
the first use of intersection keys, if #589's Step 2 is ever built.

## Evidence

- `HermiT` rows: `~/rustdl/missed-net/tsv/hermit/ore_ont_15682.tsv.gz`.
- rustdl output: `~/rustdl/sweeps/bugfix/589/step2/15682-dc543a7f.json` (`15682.json` is the
  `ac7ff1ee` run, before #639; the 12 rows are missing in both).
- Found by the Fable review of the #589 Step 2 plan (`~/rustdl/sweeps/bugfix/589/step2/plan.md`).

## Resolved (re-verified 2026-12-16)

#723 replaces each use of a defined datatype by its definition, and conversion already folds
a top-level `DataIntersectionOf` of double facets into one key. On `main` `b762320b` (and on
the #722 PR4 branch), `classify --json --pair-timeout-ms 1000` on `ore_ont_15682` gives the
two equivalence groups `HighPriceWine ≡ LowPriceWine ≡ MediumPriceWine` and
`HighUWSWine ≡ LowUWSWine ≡ MediumUWSWine` (the 12 rows). `dropped` is only
`{"DatatypeDefinition: not used": 7}` (the definitions themselves, listed by #723).
`completeness_guaranteed` stays false because of `data_case_split_risk`, which is #589's,
not this miss. Since #722 PR4, an intersection is also lowered under a data cardinality, a
complement and a union member, and an empty one under `∀` and Range
(`crates/owl-dl-reasoner/tests/data_intersection_lowering.rs`).
