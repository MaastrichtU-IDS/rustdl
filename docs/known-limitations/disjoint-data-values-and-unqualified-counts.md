# Disjoint data properties: shared values compared exactly only within a bucket (#645)

**Status:** open, signalled. These are sound misses: a negative answer may be wrong, and every surface says so.

#645 counts an unqualified `≥n d` (n ≥ 2) against `d`'s data filters, and treats one value demanded on both members of a `DisjointDataProperties` pair as a clash. The shared-value check fires when both demands narrow to the **same single value**. It compares within one datatype bucket, and across the integer point and enumeration buckets.

## What it does not compare

HermiT reads `C` unsat in each of these; rustdl reads it satisfiable. Probes are in `~/rustdl/sweeps/wB/645/fable/`, and the residuals are pinned in `crates/owl-dl-reasoner/tests/unqualified_count_disjoint_dp.rs` (`residuals_are_not_certified`).

- **Integer against decimal** (`b_intdec`): `hasValue(d, "1"^^xsd:integer) ⊓ hasValue(e, "1.0"^^xsd:decimal)`. They are one value, but they sit in different buckets.
- **An IEEE, decimal, date or dateTime point against an enumeration of the same type** (`wb_fpset`): `hasValue(d, 1.5f) ⊓ ∃e.{1.5f}`. Points and enumerations are separate buckets for these types.
- **Pigeonhole** (`b_pigeon`): `≥2 d.{1, 2} ⊓ hasValue(e, 1)`. The range is not a single value, so `d`'s two values must include 1; seeing that needs counting across the pair.
- **The IEEE zero point on both members** (`b_zero_same`): `hasValue(d, 0.0f) ⊓ hasValue(e, 0.0f)`. Since #590 a zero point counts as two values, so it is not a single value.
- **Pigeonhole over exactly compared keys** (`b/r1`, `b/r2`, `b/r7`, and the `ABox` form `a/r1a`). For example, `≥2 d.int[1,2] ⊓ ∃e.int[1,2]`, or boolean ranges on both with `≥2 d ⊓ ∃e`.
- **Language-tagged values** (`u37`, `u37b`, `a/u37a`): `lang:` keys have no counting range, so nothing compares them.
- **A filter that reaches a member through another super-property** (`u66`, `a/u66a`): `d1 ⊑ d`, `d1 ⊑ p`, `Range(p, {1})`, `∃d1.⊤ ⊓ hasValue(e, 1)`.
- **Interval unions** (`iset:` keys) are not read by the shared-value check.

## Signal

Any `DisjointDataProperties` pair of data roles sets `data_case_split_risk` (`disjoint_data_value_risk` in `convert.rs`). A role counts as a data role when the property hierarchy connects it, up or down, to one carrying a `DKey`. So:
- `sat` and `explain` print the case-split note, also where the shared-value check decides the answer;
- every surface's `completeness_guaranteed` is `false`;
- `consistent` on an undecided `ABox` form says "consistent" with the caveat, never as a determined verdict. This holds on the main tableau too (`RUSTDL_WEDGE_CONSISTENCY=0`).

## Classify on unqualified counts that reach the class indirectly

Classify routes a class to the main tableau when its axioms carry the count: `C ⊑ ≥n d`, `C ⊑ ¬(≤k d)` (converted to `C ⊓ ≤k d ⊑ ⊥`), `C ⊓ A ⊑ ⊥` with `A ≡ ≤k d`, and a demand on a disjoint data role.

Where the count reaches `C` some other way, classify still trusts the wedge's `Sat`, and reads `C` satisfiable where `sat` says unsat. With `Range(d, boolean)` throughout (probes in `~/rustdl/sweeps/wB/645/fable-delta-647/`):
- `DisjointClasses(C, ≤2 d)` (`f19`, `g05`);
- `B ≡ ¬A`, `A ≡ ≤2 d` (`f18`);
- `C ⊑ ¬(≤2 d ⊔ B)` (`f15d`);
- `C ⊑ ∃r.¬A` (`f25`);
- `f29`;
- a `DisjointUnion` (`g06`);
- a domain or range of `¬≤2 d` (`g07`, `g08`);
- a chain `≤2 d ⊑ A ⊑ B`, `C ⊑ ¬B` (`g09`). It reports this through `trusted_sat_refutations`, the same as main, and `completeness_guaranteed` is `false`.

## Classify and realize on the `ABox` count (issue shape 3)

`consistent` reads `Range(d, xsd:boolean)`, `a : ≥3 d` inconsistent (`ab_bool`, `u63`). `classify` and `realize` still read it consistent, with `relies_on_trusted_consistency: true`, so the caveat is shown. Their consistency check trusts the wedge on this pool. This is why #647 says Refs #645, not Fixes.

Literals that conversion drops (`xsd:token`, `rdf:PlainLiteral` mixed into a range) are reported in `dropped` (`a_plain`, `b_str_tok`, `a_intdec`).

## Unqualified `≥1`

An unqualified `≥1 d` / `∃d.rdfs:Literal` is counted only on a member of a disjoint data pair. Elsewhere it can clash only against an empty filter, which is an empty key that #589 signals. This keeps the main-tableau gates off the many ordinary `≥1 d` restrictions; on the ORE pool the change reaches 2 files.
