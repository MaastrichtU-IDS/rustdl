# Three string ranges that meet pairwise, on classify's saturation fast path (signalled)

**Date:** 2026-12-16 · **Status:** known, signalled, not planned (#722 PR4) ·
**Severity:** a sound miss on `classify` only · **Corpus reach:** not measured; one ORE
file uses string patterns at all (`ore_ont_9600`)

## Shape

```
FunctionalDataProperty(:p)
SubClassOf(:A ObjectIntersectionOf(
    DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]+"))
    DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[bc]+"))
    DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ac]+"))))
```

`A`'s one `p` value would be in all three languages. Any two meet (`b+`, `c+`, `a+`), but
all three do not, so `A` is unsatisfiable.

## What rustdl does

Conversion seeds disjointness only between pairs of keys (#728), and no pair is disjoint
here. The tableau's per-node string check (#737) intersects all the keys on one node and
finds the clash, so the single-class queries (`sat`, `sat-expr`) and `classify` on a
non-Horn ontology report `A` unsat. A Horn ontology like this one is classified on the EL
saturation fast path, which has no per-node check, so `classify` does not report `A`.

## Signal

The data case-split risk (#589): keys of one value space meet with no seeded edge between
them, so `data_case_split_risk` is set and `completeness_guaranteed` is false.

## Why it stays

The fix would be an n-ary string check in the EL saturator, which #722's design left
unchanged, and the miss is signalled. The canaries are `string_counting.rs` P4/P4s/P4d; the soundness net
generates the shape (`s_triple`, tier H).
