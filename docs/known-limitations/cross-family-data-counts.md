# Qualified data counts against a filter of another value space (#651)

**Status:** open, signalled. The remaining cases are sound misses, and each carries a caveat or a dropped-axiom count.

Since #651 a data filter (a data `∀` on the property or a super-property, from a class or from `DataPropertyRange`) confines every value of the property to its value space. A qualified demand in another value space is then a clash:
- `Range(d, xsd:boolean)` with `a : ≥2 d.{1, 2}` is inconsistent;
- `C ⊑ ¬≤0 d.{1}` is unsat.

A set demand against an interval filter of the same value space (or the reverse) is counted too: `Range(d, float[0, 1])` with `≥2 d.{5f, 6f}`.

The families follow `seed_cross_bucket_disjoint`:
- the integers and decimals form one family, since an integer is a decimal;
- float, double, string, boolean, anyURI and dateTime are each a family of their own.

## `xsd:date` is unadjudicated, not a miss

`xsd:date` takes no part. Whether a date and a dateTime (or an integer) can be the same value has no oracle:
- HermiT rejects `xsd:date` (`UnsupportedDatatypeException`);
- Konclude reads `Range(d, xsd:date)` with `≥1 d.{dateTime}` consistent (probes `f09`, `f09b`, `f09c` in `~/rustdl/sweeps/wB/651/fable/`).

rustdl reads them consistent, and `tests/cross_family_count.rs` pins that.

## Signalled residuals

- **Counts or filters with no counting range:**
  - a language-tagged count (`≥2 d.{"a"@en, "b"@en}` with `Range(d, xsd:string)`, `f05`);
  - an `rdf:PlainLiteral` range (`f07`);
  - a complement range (`DataComplementOf(xsd:boolean)`, `f10c`).

  These set `data_case_split_risk` (`uncounted_filter_risk` in `convert.rs`). HermiT reads them inconsistent.
- **Ranges dropped at conversion** (`xsd:dateTimeStamp`, `owl:real`, a `DataUnionOf` across families: `f25`, `f27`, `f30b`) are reported in `dropped`.
- **A count carried by a property range** (`ObjectPropertyRange(r, ≥2 d.{1, 2})`, `f18d`). `sat` refutes the class. Classify does not route it to the main tableau: it trusts the wedge `Sat`, which `trusted_sat_refutations` signals, and `completeness_guaranteed` is `false`.

Filters that span several value spaces (a union such as `boolean ⊔ integer`, or a complement) are never treated as one family's filter. The negatives in `tests/cross_family_count.rs` pin this.
