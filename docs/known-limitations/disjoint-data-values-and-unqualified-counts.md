# Disjoint data properties: shared values compared exactly only within a bucket (#645)

**Status:** open, signalled. These are sound misses: a negative answer may be wrong, and every surface says so.

#645 counts an unqualified `≥n d` (n ≥ 2) against `d`'s data filters, and treats one value demanded on both members of a `DisjointDataProperties` pair as a clash. The shared-value check fires when both demands narrow to the **same single value**. It compares within one datatype bucket, and across the integer point and enumeration buckets.

## What it does not compare

HermiT reads `C` unsat in each of these; rustdl reads it satisfiable. Probes are in `~/rustdl/sweeps/wB/645/fable/`, and the residuals are pinned in `crates/owl-dl-reasoner/tests/unqualified_count_disjoint_dp.rs` (`residuals_are_not_certified`).

- **Integer against decimal** (`b_intdec`): `hasValue(d, "1"^^xsd:integer) ⊓ hasValue(e, "1.0"^^xsd:decimal)`. They are one value, but they sit in different buckets.
- **An IEEE, decimal, date or dateTime point against an enumeration of the same type** (`wb_fpset`): `hasValue(d, 1.5f) ⊓ ∃e.{1.5f}`. Points and enumerations are separate buckets for these types.
- **Pigeonhole** (`b_pigeon`): `≥2 d.{1, 2} ⊓ hasValue(e, 1)`. The range is not a single value, so `d`'s two values must include 1; seeing that needs counting across the pair.
- **The IEEE zero point on both members** (`b_zero_same`): `hasValue(d, 0.0f) ⊓ hasValue(e, 0.0f)`. Since #590 a zero point counts as two values, so it is not a single value.
- **Interval unions** (`iset:` keys) are not read by the shared-value check.

## Signal

A disjoint pair of data roles carrying any key outside the exactly compared families (integer points, ranges and enumerations, strings, booleans, URIs, language-tagged strings) sets `data_case_split_risk` (`disjoint_data_value_risk` in `convert.rs`). So:
- `sat` and `explain` print the case-split note;
- every surface's `completeness_guaranteed` is `false`.

The `consistent` verdicts on these ontologies are right: `C` is a TBox class, and the ontologies are consistent (HermiT agrees).

Literals that conversion drops (`xsd:token`, `rdf:PlainLiteral` mixed into a range) are reported in `dropped` (`a_plain`, `b_str_tok`, `a_intdec`).

## Unqualified `≥1`

An unqualified `≥1 d` / `∃d.rdfs:Literal` is counted only on a member of a disjoint data pair. Elsewhere it can clash only against an empty filter, which is an empty key that #589 signals. This keeps the main-tableau gates off the many ordinary `≥1 d` restrictions; on the ORE pool the change reaches 2 files.
