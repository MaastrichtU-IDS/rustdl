# Datatype coverage

What rustdl does with each datatype IRI, and which signal reports a weakening. Measured on the
#759/#760 branch with `rustdl classify --json` on `DataPropertyRange(:p T)`,
`DataPropertyRange(:p xsd:integer)` (or `xsd:string`) and `SubClassOf(:C DataSomeValuesFrom(:p
rdfs:Literal))`, and on `DataHasValue` / `DataPropertyAssertion` with a literal of each type.
String types have their own page, [`string-datatypes.md`](string-datatypes.md).

The OWL 2 datatype map is Structural Specification §4. A datatype outside it makes an ontology
non-DL (§5.2), so no answer over one is owed; what is owed is that a weakening is reported.

**Signals.** `dropped` (Rust `stats().dropped`, `classify --json`'s `dropped` block, Python's
`dropped_axioms` and `DroppedAxiomsWarning`) counts every axiom dropped *or kept in a weaker
form*. A non-empty `dropped` makes `completeness_guaranteed` false. `completeness_guaranteed` is
also false for reasons that are not drops (any `∀`, `≤n` or functional property, for example);
read it, not `dropped` alone, to decide whether a negative answer is certified.

## In the OWL 2 datatype map

| Datatype | Behaviour |
|---|---|
| `xsd:integer` and its derived types, `xsd:decimal`, `xsd:float`, `xsd:double` | Exact keys (ranges, facets, enumerations, literals). `xsd:unsignedLong` ranges are dropped (`unsupported data range`). |
| `xsd:string`, `rdf:langString`, `rdf:PlainLiteral`, the derived string types | See [`string-datatypes.md`](string-datatypes.md). A bare `rdf:langString` range (reserved vocabulary, **not** in the map, so the input is not OWL 2 DL) is reasoned with the RDF 1.1 value space (Concepts §3.3, Semantics §7) and every axiom using it is counted in `dropped` as `approximated (rdf:langString: outside the OWL 2 datatype map; RDF 1.1 value space assumed)`. `HermiT` reads it as holding plain strings, so the two diverge (e.g. against `"abc"`; `assurance/oracle-defects.md`, *Limits that are not defects*). The `TBox` clash with `xsd:string` is not claimed. Since the #759 survey, is disjoint from the numeric, temporal, boolean and `anyURI` keys; before, `rdf:langString` with `xsd:integer` was satisfiable and certified (`HermiT`: unsat). |
| `xsd:boolean`, `xsd:anyURI` | Exact keys. |
| `xsd:dateTime` | Exact keys for timezone-less values (integer seconds). A literal with a timezone or fractional seconds is dropped (`unsupported data range`). |
| `xsd:dateTimeStamp` | **#760.** One key `S` for the bare type; `dateTimeStamp[facets]` is `S ⊓ dateTime[facets]` (timezone-less `xsd:dateTime` facet values only; a timezoned bound is dropped). `S ⊑ xsd:dateTime`; `S` is disjoint from every other datatype family, from every timezone-less enumeration, and from every timezone-less range at most 28h wide (below). A `dateTimeStamp` literal always has a timezone, so it is dropped as for `xsd:dateTime`. |
| `owl:real`, `owl:rational` | Dropped (`unsupported data range`). |
| `xsd:hexBinary`, `xsd:base64Binary` | Dropped (`unsupported data range`). A literal of either type against a range of another datatype family is still found inconsistent. |
| `rdf:XMLLiteral` | Dropped (`unsupported data range`). |
| `rdfs:Literal` | Exact (the top data range). |

## Outside the map

| Datatype | Behaviour |
|---|---|
| `xsd:date` | **#759.** Kept: ranges, facets, enumerations and literals get keys ordered among themselves, so `∃p.date[≥ d] ⊑ ∃p.date` is found. But `xsd:date` is in no datatype family, so it is disjoint from another datatype only inside one data range (`DataIntersectionOf(xsd:date xsd:integer)` is empty), never across ranges (`HermiT` rejects `xsd:date`, so no oracle adjudicates such a clash). Every axiom that uses it, as a data range or a literal's datatype, directly or through a `DatatypeDefinition` alias, is counted in `dropped` as `<kind>: approximated (xsd:date: outside the OWL 2 datatype map, cross-datatype disjointness only within a single data range)`. Before #759 nothing was reported and `completeness_guaranteed` stayed true. |
| `xsd:time`, `xsd:gYear`, `xsd:gYearMonth`, `xsd:gMonth`, `xsd:gMonthDay`, `xsd:gDay`, `xsd:duration`, `xsd:dayTimeDuration`, `xsd:yearMonthDuration` | Dropped (`unsupported data range`). |
| `xsd:anySimpleType`, `xsd:anyAtomicType`, `xsd:NOTATION`, `xsd:QName`, `xsd:ENTITY`, `xsd:ENTITIES`, `xsd:ID`, `xsd:IDREF`, `xsd:IDREFS`, `xsd:NMTOKENS`, `xsd:precisionDecimal` | Dropped (`unsupported data range`). |
| A user datatype with no `DatatypeDefinition` | Dropped (`unsupported data range`). |

The literal pre-check (`data_axioms.rs`, `dt_family`) also finds a literal of a temporal type
(`date`, `time`, the `g*` types, `duration`) inconsistent with a numeric, string or boolean
range, even where the axiom itself is dropped.

## `xsd:dateTimeStamp` against timezone-less ranges

The `xsd:dateTime` keys hold timezone-less values; `xsd:dateTimeStamp` values all have a
timezone. By XML Schema's order (OWL 2 §4.7), a timezone-less `t` is below a timezoned `u` only
when `t + 14h < u`, above it only when `u < t − 14h`, and never equal to it. So a range `[a, b]`
(inclusive or not) holds a timezoned value iff `b − a > 28h`; a range open on either side always
does. `HermiT` agrees at the boundary: 28h is empty, 28h + 1s is not.

**Residuals.**
- *A combination of ranges.* `S ⊓ [a, ∞) ⊓ (−∞, b]` with `b − a ≤ 28h` is empty, but each
  pair is not, and only pairs are seeded. When `S` meets a range key that admits timezoned
  values and some other bounded range key, `dropped` gets one
  `xsd:dateTimeStamp: approximated (combinations of bounded dateTime ranges)`.
- *Counting against a timezoned demand.* An `∃p.S` successor is counted as an `xsd:dateTime`
  value through an entailed `∃p.dateTime` demand, but not as a value distinct from a
  timezone-less one, so `∃p.S ⊓ ∃p.{t} ⊓ ≤1 p.dateTime` stays satisfiable (`HermiT`: unsat).
  Any `≤n` makes `completeness_guaranteed` false, so the answer is not certified.
- *Timezoned literals.* As for `xsd:dateTime`, a literal with a timezone is dropped and
  reported.
