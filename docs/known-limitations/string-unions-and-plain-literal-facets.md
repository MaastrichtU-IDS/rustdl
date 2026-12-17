# String unions outside `∃`, and `rdf:PlainLiteral` facets, are dropped (signalled)

**Date:** 2026-12-16 · **Status:** known, signalled, not planned (#722 PR4) ·
**Severity:** a sound miss; every surface reports the drop · **Corpus reach:** 0 files

## U: a `DataUnionOf` of string ranges, anywhere but a top-level `∃`

```
SubClassOf(:A DataAllValuesFrom(:p DataUnionOf(
    DatatypeRestriction(xsd:string xsd:pattern "a+")
    DatatypeRestriction(xsd:string xsd:pattern "b+"))))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "c+")))
```

`A` is unsatisfiable (a value in `c+` is in neither `a+` nor `b+`). rustdl drops the first
axiom and does not report `A` unsat. The same holds for a union used as a
`DataPropertyRange`, inside a `DataComplementOf`, under a data cardinality, or nested in a
`DataIntersectionOf`.

**What is exact:** a union directly under `∃` (`∃p.(K1 ∪ K2)` is `∃p.K1 ⊔ ∃p.K2`), and a
union of enumerations anywhere (it is one enumeration).

**Why:** a string range lowers to one key, which is a conjunction of patterns plus a length
interval. A union of keys would need a new kind of key (a canonical union of such terms),
with its own identity, display and relations: about 2–3 core-h, for no file in the ORE pool
or the curated corpus.

## PL: `rdf:PlainLiteral` with facets

```
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(rdf:PlainLiteral xsd:pattern "a+.*")))
```

The facets of `rdf:PlainLiteral` (`xsd:pattern`, `xsd:length`, `xsd:minLength`,
`xsd:maxLength`, `rdf:langRange`) apply to a (string, language tag) pair, which needs a
second component in the key. The axiom drops. Bare `rdf:PlainLiteral` and plain literals
are exact (#322). No file in the corpus uses these facets (#722 census, 2026-12-15).

## Signal

Both shapes drop the axiom and count it in `dropped` under
`"<kind>: unsupported data range"`, so `completeness_guaranteed` is false on every surface.

## Reproduce

`main` after #722 PR4, `rustdl classify --json`: `A` is not in `unsatisfiable`, and `dropped`
is `{"SubClassOf: unsupported data range": 1}`.
The soundness net carries the U shape as generated motifs (`s_union_all`, tier H), with the
miss in `tests/soundness-net/known.tsv`.
