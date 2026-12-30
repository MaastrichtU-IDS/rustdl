# Oracle defects: Konclude, HermiT and KM

This register lists the known defects of the two peer reasoners rustdl uses as its oracle, and of
KM, a third reasoner consulted in reviews.
Use it before you read a peer's answer as ground truth, and add to it when an adjudication
shows a peer is wrong.

**The rules it supports** (the reasons are in `CLAUDE.md` and `docs/claude-md-history.md`):
- A peer's silence is not a non-entailment, and a peer's positive answer is not proof. Konclude
  under-reports (K9). HermiT under-reports on some data shapes (H2), and on others inverts the
  verdict in both directions (H1). Prove a FP or a MISS with a discriminating control: a nearby case where
  the same peer does report the relation.
- Where Konclude and HermiT disagree, exclude the item, or go to the semantics. A majority is not
  an oracle.
- Name the shape and the operator before citing a peer. On data cardinalities the peers fail in
  opposite directions (K6 vs H2), and HermiT reads the same data range correctly in one spelling
  and wrongly in another (H1).

**Versions.**
- Konclude: `v0.7.0-1138 - 500e11d9 (Jun 19 2021)`. This is what `konclude -h` prints on this
  host and what `docs/2026-08-04-konclude-cardinality-mechanism.md` names. Most records do not
  name a build, so the version is assumed for those entries, not proven.
- HermiT: `1.4.5.456`, inside `~/rustdl/peers/robot.jar`
  (`META-INF/maven/net.sourceforge.owlapi/org.semanticweb.hermit/pom.properties`). It is run
  through `org.semanticweb.HermiT.cli.CommandLine` (`scripts/gen/oracle.py`). Older records name
  HermiT 1.4.3 (`docs/2026-08-03-max-body-vars.md`); where a source does not name its version,
  the entry says so.

**Status.** Michel reports that km reported the previously confirmed defects upstream.
For the later datatype entries H8–H11, upstream status is unknown.
No upstream link is recorded in this repo. Do not post upstream from here. H6 is a candidate, not a
confirmed defect.

**Sourcing.** Each entry cites its record. An example marked *illustrative* is built from the
record's description, not copied from a stored case file, and was not re-run for this register.
A claim marked *unverified* has no record behind it.

## Index

| id | oracle | shape | direction | status |
|---|---|---|---|---|
| K1 | Konclude | `Reflexive(r)` + `Asymmetric(r)` with a declared individual | wrong `consistent` | reported upstream (km) |
| K2 | Konclude | an ABox role assertion that breaks `Asymmetric` / `Irreflexive` / `DisjointObjectProperties` | wrong `consistent` | reported upstream (km) |
| K3 | Konclude | a functional role into a nominal cover | wrong `consistent` | reported upstream (km) |
| K4 | Konclude | a range on a chain-derived edge between generated witnesses | under-report, and one wrong `consistent` | reported upstream (km) |
| K5 | Konclude | `xsd:integer` vs `xsd:decimal` values | 3 false entailments, 1 under-report | reported upstream (km) |
| K6 | Konclude | `≥n` over a `DataUnionOf` of enumerations | under-report | reported upstream (km) |
| K7 | Konclude | `xsd:pattern` (no support) | derives nothing a pattern entails | reported upstream (km) |
| K8 | Konclude | the four #708 canaries (inverse-functional, `≤1`, role-hierarchy interactions) | disagrees with a hand proof | reported upstream (km) |
| K9 | Konclude | general under-reporting on real ontologies | under-report | reported upstream (km) |
| K10 | Konclude | input handling: exit 0 on junk, raw W3C wine RDF, ro's ROBOT OFN, `oop_inv1t` | lost or refused input | reported upstream (km) |
| H1 | HermiT | `≤n` / `=n` / `¬≥n` over a `DataIntersectionOf` | inverted verdict | reported upstream (km) |
| H2 | HermiT | `≤n` / `=n` over a `DataUnionOf` of enumerations | under-report | reported upstream (km) |
| H3 | HermiT | `xsd:pattern` compiled as brics syntax, not XSD | wrong match on 24 of 51 cases | reported upstream (km) |
| H4 | HermiT | the derived string types | incomplete (*unverified detail*) | reported upstream (km) |
| H5 | HermiT CLI | parse failures and exceptions exit 0 | empty or missing taxonomy | reported upstream (km) |
| H6 | HermiT | `≥2` over a timezone-less one-instant `dateTime` range | satisfiable (**candidate**) | candidate; not confirmed |
| H7 | HermiT | midnight and fractional seconds | incorrect dateTime identity | see #773 |
| H8 | HermiT | strict float bounds at either outer infinity | accepts empty ranges | reproduced locally |
| H9 | HermiT | `"+INF"^^xsd:float` | malformed literal error | reproduced locally |
| H10 | HermiT | `{INF} ∩ (> INF)` | accepts an impossible witness | reproduced locally |
| H11 | HermiT | opposite assertions on integer 3 and decimal 3.0 | accepts inconsistent ontology | reproduced locally |
| H12 | HermiT | universal over the inverse of a declared inverse (#815) | misses three unsatisfiable classes | reproduced locally |
| H13 | HermiT | a nested chain role also used inversely in another inclusion (#823) | misses one unsatisfiable class | reproduced locally |
| H14 | HermiT | a chain into one of two equivalent roles, plus a second chain into the other | under-report | reproduced locally |
| H15 | HermiT | an individual asserted to be one of two others (#902) | false types | reproduced locally |
| H16 | HermiT | a chain or transitive role that goes through an inverse | misses a subsumption, or an unsatisfiable class | reproduced locally |
| H17 | HermiT | DL-safe rules beside an inconsistent TBox and ABox | wrong `consistent`, not on every run | reproduced locally |
| H18 | HermiT | `≥2 r {i}` plus a DL-safe rule on other properties | wrong `consistent` | reproduced locally |
| H19 | HermiT | a transitivity axiom written as a chain through a declared inverse | wrong `inconsistent` | reproduced locally |
| H20 | HermiT | `≤1` over a `DataUnionOf` of overlapping ranges, beside `≥2` | misses an unsatisfiable class | reproduced locally |
| H21 | HermiT | a rule with an empty head | wrong `consistent` | reproduced locally |
| H22 | HermiT | rule `sameAs(x,x) → differentFrom(x,x)` | wrong `consistent` | reproduced locally |
| H23 | HermiT | `+0` and `-0` of `xsd:float` / `xsd:double` counted as one value | wrong `consistent`, misses an unsatisfiable class | reproduced locally |
| KM1 | KM v170 | a range axiom beside a recursive chain `r0 ∘ r0 ∘ r3 ⊑ r3` | false subsumption | fixed in KM v2.1.3 |
| KM2 | KM v1.7.0 | converse, symmetric and sub-roles with two chains | false subsumption | fixed in KM v2.1.3 |
| KM3 | KM v1.7.0 | `DisjointUnion` with `owl:Thing`, inverses and a chain | wrong `inconsistent` | fixed in KM v2.1.3 |

Not defects, but often mistaken for one: see *Limits that are not defects* at the end.

---

## Konclude

### K1. `Reflexive(r)` + `Asymmetric(r)` with a declared individual: wrong `consistent`

- **Example** (`scripts/gen/fixtures/konclude-reflexive-asymmetric.ofn`):
  ```
  Prefix(:=<http://gen.rustdl/o#>)
  Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
  Ontology(<http://gen.rustdl/o>
  Declaration(Class(:C0)) Declaration(ObjectProperty(:r0)) Declaration(NamedIndividual(:a0))
  AsymmetricObjectProperty(:r0)
  ReflexiveObjectProperty(:r0)
  )
  ```
- **Wrong vs right.** Konclude writes a consistent hierarchy; the ontology is inconsistent.
  - `Reflexive(r0)` makes `r0(x, x)` hold for every `x`, and `Asymmetric(r0)` forbids that.
  - A domain is never empty, so no model exists.
  - HermiT (`InconsistentOntologyException`), JFact (via robot) and rustdl say inconsistent.
  - Konclude answers correctly when the `NamedIndividual` declaration is removed, so the declaration
    is what triggers it.
- **Guard.**
  - The generated net's oracle requires both peers to agree, so such cases are `peer-disagree` and
    are never scored.
  - `scripts/gen/shrink.py` has a `peer:konclude-consistent` predicate to shrink new instances into
    fixtures.
  - The cost is a blind spot: a rustdl miss of such an inconsistency would be invisible to the net.
- **Found.** #363 step 3, control case 83. Source: `docs/assurance/query-surface-ledger.md`,
  *Peer disagreements*.

### K2. An ABox role assertion that breaks a role characteristic: wrong `consistent`

- **Shape.** `r(a,a)` or `r(a,b)` asserted against `Asymmetric`, `Irreflexive` or
  `DisjointObjectProperties`, in some cases through the role hierarchy. 16 of the 21
  Konclude-consistent / HermiT-inconsistent control cases have this shape, plus one
  `EquivalentClasses(C ObjectComplementOf(C))`. The ledger's split is ambiguous: 5 + 16 + 1 is 22,
  and its total is 21. All 21 declare a named individual.
- **Example** (*illustrative, not run*; the 16 cases are not stored as fixtures). A later run's
  45 peer disagreements share this pattern. Its six hand-shrunk cores all use the
  characteristic's `r⁻` form (`docs/assurance/query-surface-ledger.md`, *Peer disagreements (45,
  not scored)*), so the example uses that form too:
  ```
  Prefix(:=<http://e/>)
  Ontology(<http://e/k2>
  Declaration(ObjectProperty(:r)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
  AsymmetricObjectProperty(ObjectInverseOf(:r))
  ObjectPropertyAssertion(:r :a :b)
  ObjectPropertyAssertion(:r :b :a)
  )
  ```
- **Wrong vs right.** On the recorded cases, Konclude: consistent. Right: inconsistent. In the
  example, `r(a,b)` and `r(b,a)` give `r⁻(b,a)` and `r⁻(a,b)`, which `Asymmetric(r⁻)` forbids.
  HermiT and rustdl say inconsistent on the recorded cases. JFact was checked on the K1 fixture
  only.
- **Guard.** As K1: such cases are peer disagreements and are never scored.
- **Found.** #363 step 3. Source: `docs/assurance/query-surface-ledger.md`, *Peer disagreements*;
  the 21-case breakdown is also in the K1 fixture's header.

### K3. A functional role into a nominal cover: wrong `consistent`

- **Example** (`scripts/gen/fixtures/konclude-functional-nominal-cover.ofn`, 9 axioms):
  ```
  Prefix(:=<http://example.org/fz#>)
  Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
  Ontology(<http://example.org/z144min>
  Declaration(Class(:C2)) Declaration(ObjectProperty(:r0)) Declaration(ObjectProperty(:r1))
  Declaration(NamedIndividual(:i0)) Declaration(NamedIndividual(:i1))
  Declaration(NamedIndividual(:i2)) Declaration(NamedIndividual(:i3))
  FunctionalObjectProperty(:r1)
  DifferentIndividuals(:i0 :i3) DifferentIndividuals(:i1 :i2)
  DifferentIndividuals(:i1 :i3) DifferentIndividuals(:i2 :i3)
  SubClassOf(owl:Thing ObjectUnionOf(ObjectOneOf(:i2 :i0 :i1) :C2))
  SubClassOf(:C2 ObjectSomeValuesFrom(:r1 ObjectAllValuesFrom(:r0 ObjectOneOf(:i1))))
  ObjectPropertyAssertion(:r1 :i3 :i0)
  ObjectPropertyAssertion(:r0 :i0 :i2)
  )
  ```
- **Wrong vs right.** Konclude: consistent. Right: inconsistent, by this chain:
  1. `i3` differs from `i0`, `i1` and `i2`, so `⊤ ⊑ {i2, i0, i1} ⊔ C2` puts `i3` in `C2`.
  2. `C2 ⊑ ∃r1.∀r0.{i1}`, with `r1` functional and `r1(i3, i0)`, gives `i0 : ∀r0.{i1}`.
  3. `r0(i0, i2)` then forces `i2 = i1`, against `DifferentIndividuals(i1 i2)`.

  HermiT (`InconsistentOntologyException`) and rustdl say inconsistent. This is a wrong answer,
  not an under-report.
- **Guard.** As K1 (peer disagreement, never scored).
- **Found.** #490 PR-2 fuzz, seed 144. Source: the fixture's header and
  `docs/assurance/query-surface-ledger.md`.

### K4. A range on a chain-derived edge between generated witnesses: under-report, and one wrong `consistent`

- **Example** (`crates/owl-dl-verify/tests/fixtures/chainrange.ofn`):
  ```
  Prefix(:=<http://ex.org/>)
  Ontology(<http://ex.org/cr>
  Declaration(Class(:A)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:C)) Declaration(Class(:D))
  Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:u)) Declaration(ObjectProperty(:r))
  SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)
  ObjectPropertyRange(:r :F)
  SubClassOf(:F :G)
  SubClassOf(:C ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:u :A)))
  SubClassOf(ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:u :F)) :D)
  )
  ```
- **Wrong vs right.**
  - `C ⊑ D` is entailed: for `x ∈ C`, `t(x,y) ∧ u(y,z)` gives `r(x,z)` by the chain, so `z ∈ F`
    by the range, and `x ∈ ∃t.∃u.F ⊑ D`. HermiT derives it; Konclude reports nothing.
  - On probe p5 (p3 plus `x : C`, with `Disjoint(A, F)`) Konclude answers `consistent`, where
    HermiT and rustdl answer inconsistent. That is a wrong answer, not only an under-report.
  - Discriminating controls in the record: Konclude derives `C ⊑ D` when the range is on `u`
    directly, and gets the chain without a range (p1) and the asserted-individual form (p4) right.
- **Guard.** The adjudication went to HermiT. rustdl's own TBox miss here is tracked in the same
  document.
- **Found.** Adjudication of `chainrange` (2026-08-29). Source:
  `docs/benchmarks/2026-08-29-chain-induced-range-adjudication.md`, including the full probe ladder.

### K5. `xsd:integer` vs `xsd:decimal`: false entailments

- **Shape.** Konclude places decimal values and decimal ranges in `xsd:integer`. On #247's 29
  probes it derives that `"12.5"^^xsd:decimal`, the decimal interval `[1, 3]` and
  `{1.0, 2.5}` lie in `xsd:integer`. That is three false positives, plus one under-report. It
  appears to treat the two value spaces as one.
- **Example** (*illustrative*; the 29 probes are not stored in the repo):
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/k5>
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(DataProperty(:p))
  EquivalentClasses(:A DataSomeValuesFrom(:p DataOneOf("12.5"^^xsd:decimal)))
  EquivalentClasses(:B DataSomeValuesFrom(:p xsd:integer))
  )
  ```
- **Wrong vs right.** A Konclude-style answer would put `A ⊑ B`. Right: no subsumption. 12.5 is
  not an integer, and the OWL 2 value space of `xsd:integer` is a proper subset of
  `xsd:decimal`'s.
- **Guard.** **Adjudicate integer/decimal shapes with HermiT** (`CLAUDE.md`, measurement rules);
  HermiT agreed on all 29 probes. The integer ⊂ decimal trap, and the 1.5 row both peers get
  right, are in `docs/known-limitations/dkey-numeric-buckets-are-not-disjoint.md`.
- **Found.** #247 (`RUSTDL_DKEY_INT_DECIMAL_CROSS`). Source: `docs/claude-md-history.md`
  (search "KONCLUDE IS NOT AN ORACLE FOR INTEGER-VS-DECIMAL").

### K6. `≥n` over a `DataUnionOf` of enumerations: under-report

- **Example** (*illustrative*, the shape the record names):
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/k6>
  Declaration(Class(:A)) Declaration(DataProperty(:p))
  SubClassOf(:A DataMinCardinality(3 :p DataUnionOf(DataOneOf("1"^^xsd:integer) DataOneOf("2"^^xsd:integer))))
  )
  ```
- **Wrong vs right.** Right: `A` is unsatisfiable, because the union has two values and `≥3`
  needs three. Konclude and JFact under-report it; HermiT is right on `≥n` (but see H2 for
  `≤n`/`=n`).
- **Guard.** Name the operator before citing a peer. rustdl flattens a union of enumerations
  exactly, for every count operator.
- **Found.** The data-union cardinality fix. Source: `docs/claude-md-history.md` (search "THE PEERS
  SPLIT BY OPERATOR").

### K7. No `xsd:pattern` support

- **Example** (assurance's probe, `~/rustdl/sweeps/assurance/722/pr4/kon/k1.ofn`):
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/k1>
  Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) Declaration(DataProperty(:p))
  SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a+")))
  SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "b+")))
  EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]+")))
  SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa")))
  SubClassOf(:C DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:maxLength "1"^^xsd:integer)))
  )
  ```
- **Wrong vs right.** Konclude classifies `A`, `B` and `C` as plain subclasses of `owl:Thing`
  (`kon/k1.kon.owl`). Right:
  - `A` is unsatisfiable: no non-empty string matches both `a+` and `b+`.
  - `A ⊑ B`, since `a+ ⊆ [ab]+`. This holds trivially once `A` is empty, and also holds for
    `∃p.a+ ⊑ B` on its own.
  - `C` is unsatisfiable: `"aa"` has length 2, against `maxLength 1`.

  So Konclude finds nothing a pattern entails.
- **Guard.** In #741, the generator profile `data_string` uses **HermiT alone**
  (`HERMIT_ONLY_PROFILES`), and its records are tagged `oracle_policy: hermit-only`. The soundness
  net's tier H rows carry the same tag. An agreement oracle would discard every case, and a peer
  that reads a pattern as plain `xsd:string` can derive false entailments.
- **Found.** #741 (#722 PR4), 2026-12-16. Source: the #741 PR description and assurance's records
  in `~/rustdl/sweeps/assurance/722/pr4/kon/`.

### K8. The four #708 canaries: disagrees with a hand proof

- **Example.** `tests/soundness-net/cases/c708-par0_abx.ofn`, `c708-cx1_abx.ofn`,
  `c708-eb2_abx.ofn` and `c708-eb2_ctl_abx.ofn`.
- **Wrong vs right.**
  - Each file asserts `Q(abx)`, so the KB is inconsistent iff `Q` is unsatisfiable.
  - HermiT is right on all four; Konclude disagrees.
  - The hand proofs are in `tests/soundness-net/MANIFEST.md`, *Hand proofs*. For example,
    par0_abx: `Q(x) → R(x, a)`, and `a ∈ A` gives `a` an `R⁻`-predecessor `k ∈ K`;
    `InverseFunctional(R)` forces `k = x`, so `x ∈ Q ⊓ K`, which is disjoint.
  - On eb2_ctl_abx (consistent), Konclude misses the entailed `P ⊑ P1`.
- **Guard.** The soundness net's tier A adopts HermiT's answer after a hand proof.
- **Found.** #708. Source: `tests/soundness-net/MANIFEST.md`.

### K9. General under-reporting on real ontologies

- **Shape.** On ORE ontologies Konclude omits entailments that HermiT reports and the semantics
  supports. Recorded instances:
  - `ore_ont_10407`, `ore_ont_9540` and `ore_ont_15682` (`docs/claude-md-history.md`, search "three
    instances now").
  - An `xsd:date` probe on which Konclude reports `A ⊑ owl:Thing` where HermiT's discriminating
    pair shows the entailment (`docs/claude-md-history.md:1664-1665`, "an eighth recorded under-report").
  - K4 and K6 above.
- **Example** (`ore_ont_15682`, re-adjudicated in the rel070 sweep on 2026-12-16). The axioms are
  verbatim from the file (its lines 324 and 884) except that IRIs are shortened to the `wine#`
  local names:
  - Three datatypes have identical definitions:
    ```
    DatatypeDefinition(:HighPriceForWine DataIntersectionOf(DatatypeRestriction(xsd:double xsd:maxInclusive "10000.0"^^xsd:double) DatatypeRestriction(xsd:double xsd:minInclusive "0.0"^^xsd:double)))
    ```
    and likewise `:LowPriceForWine` and `:MediumPriceForWine`.
  - Each class is defined over its datatype:
    `EquivalentClasses(:HighPriceWine DataSomeValuesFrom(:hasPrice :HighPriceForWine))`, and
    likewise `:LowPriceWine` and `:MediumPriceWine`.
- **Wrong vs right.**
  - Right: the three classes are equivalent, since each is `∃hasPrice.double[0, 10000]`. The three
    UWS wines over `double[0, 100]` are likewise equivalent.
  - HermiT reports both groups; Konclude reports neither. That is 12 pairs, so the MISSED net
    files this ontology under `peer_disagreement`.
- **Guard.**
  - The MISSED net and the soundness net exclude items the peers disagree on.
  - Since #741 the generated string net uses HermiT alone (K7).
  - Prove a Konclude silence with a discriminating control (`CLAUDE.md`, measurement rules).
- **Found.** Repeatedly, since the MISSED net was built. The 15682 re-adjudication is in
  `~/rustdl/sweeps/bugfix/rel070/REPORT.md`.

### K10. Input handling

- **Exit 0 on junk.** Konclude exits 0 on input it cannot read and writes an 896-byte
  Thing/Nothing-only hierarchy.
  - Guard: `scripts/gen/oracle.py` counts a run only if the hierarchy mentions every declared class
    ("hierarchy omits declared classes"), and reads inconsistency from the hierarchy, not the log.
  - Source: `scripts/gen/oracle.py` header; `scripts/gen/README.md`.
- **The raw W3C wine RDF.** Konclude loses `AlsatianWine ⊑ Wine` and 239 more pairs HermiT has,
  and omits two `food` classes.
  - Guard: both peers read the ROBOT OFN conversion (`peer_input: ofn`); rustdl's closure is
    identical on both inputs.
  - Source: `tests/soundness-net/MANIFEST.md`, *Real ontologies: input notes*.
- **ro's ROBOT OFN conversion.** Konclude fails on it ("hierarchy omits declared classes") but reads
  the raw `ro.owl`.
  - Guard: ro's peers read the raw bytes.
  - Source: as above.
- **`oop_inv1t` (#708).** Konclude rejects it, so it is excluded from the soundness net.
  - Source: `tests/soundness-net/MANIFEST.md`, *Excluded on purpose*.

---

## HermiT

### H1. `≤n` / `=n` / `¬≥n` over a `DataIntersectionOf`: inverted verdict

- **Examples** (assurance's controls, `~/rustdl/sweeps/assurance/722/pr4/i742/ctl*/`). Each is
  shown with its verdict for HermiT 1.4.5.456. Every file shares this header:
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/o>
  Declaration(Class(:A)) Declaration(DataProperty(:p))
  Declaration(DataProperty(:q)) Declaration(NamedIndividual(:i))
  ```
  - Numeric, `c-dec-dec-inter` (two values inside `[3,5]`; right: inconsistent; **HermiT:
    consistent**):
    ```
    ClassAssertion(DataMaxCardinality(1 :p DataIntersectionOf(DatatypeRestriction(xsd:decimal xsd:minInclusive "3"^^xsd:decimal xsd:maxInclusive "5"^^xsd:decimal) xsd:decimal)) :i)
    DataPropertyAssertion(:p :i "3.5"^^xsd:decimal)
    DataPropertyAssertion(:p :i "4.5"^^xsd:decimal)
    ```
  - Numeric, `c-int-out-inter` (two values outside `[3,5]`; right: consistent; **HermiT:
    inconsistent**):
    ```
    ClassAssertion(DataMaxCardinality(1 :p DataIntersectionOf(DatatypeRestriction(xsd:integer xsd:minInclusive "3"^^xsd:integer xsd:maxInclusive "5"^^xsd:integer) xsd:integer)) :i)
    DataPropertyAssertion(:p :i "1"^^xsd:integer)
    DataPropertyAssertion(:p :i "9"^^xsd:integer)
    ```
  - String, `s-inter-in` (`"a"`, `"aa"` are in `a+ ∩ [ab]+`; right: inconsistent; **HermiT:
    consistent**). `s-inter-out` (`"b"`, `"bb"` are outside it; right: consistent; **HermiT:
    inconsistent**).
    ```
    ClassAssertion(DataMaxCardinality(1 :p DataIntersectionOf(DatatypeRestriction(xsd:string xsd:pattern "a+") DatatypeRestriction(xsd:string xsd:pattern "[ab]+"))) :i)
    DataPropertyAssertion(:p :i "a")
    DataPropertyAssertion(:p :i "aa")
    ```
  - Empty intersection, `s-empty-max1`: `≤1 p.(a+ ∩ b+)` with values `"a"` and `"b"`. Right:
    consistent, since `≤1` over the empty range always holds. **HermiT: inconsistent**.
    (`s-empty-max0`, the same with `≤0`, HermiT gets right.)
  - `¬≥2` is wrong on all three `neg-*` controls (`neg-inter-aaa`, `neg-inter-bbb`,
    `neg-empty-ab`), and `=1` on `exact-inter-aaa` and `exact-inter-bbb`. On `exact-empty-ab`
    (`=1` over the empty intersection) HermiT's "inconsistent" is right.
  - In all, 19 controls in `ctl`, `ctl3` and `ctl4` use an inline intersection
    (`i742/hermit-ctl.out`, `-ctl3.out`, `-ctl4.out`):
    - 15 are within this entry's `≤` / `=` / `¬≥` shapes, and 13 of those get the wrong verdict.
      That includes two more numeric ones, `c-dec-dec-self` and `c-int-int-inter`. The 2 right
      are `s-empty-max0` and `exact-empty-ab`.
    - The 4 `dtz-*` controls are other shapes (`≥2` and complements over `dateTime`). HermiT is
      right on all four, counting `dtz-min2` by the §4.7 reading under *Limits that are not
      defects*.
  - `i742/hermit.out` (the #742 canaries themselves) has 36 more inline-intersection cases:
    - 14 are `≤1` (`*_inter`). 7 are wrong: `int4-dec4.5`, `int3-int5`, `dec4.0-int5`,
      `dec3-dec5.00`, `dec3.5-dec4.5`, `hv-dec` and `hv-int`. 7 are right.
    - 22 are `≥n` or a complement, and 21 of those are right. The one wrong, `d-dateTime-min2`,
      is H6's shape (`≥2` over a timezone-less `[t, t]`) spelled as an inline intersection.

    The `exact-*` controls have no stored expectation (`null`); their verdicts here follow the
    semantics below.
- **Controls HermiT gets right.**
  - The **facet spelling** of the same value set: `DatatypeRestriction(xsd:decimal
    xsd:minInclusive "3" xsd:maxInclusive "5")` (`c-dec-dec-facet`) and `s-facet-in` / `-out`.
  - A **`DatatypeDefinition`** of the identical intersection, used by name (`def-inter-aaa`,
    `-bbb`, `def-empty-ab`).

  So HermiT can decide these value sets, and goes wrong on an inline `DataIntersectionOf` under a
  count. The cause is not established. "It reads the range as its complement" fits the
  inversions but not `s-empty-max0`.
- **Right answers, briefly.** With two distinct asserted values both in `D`, `≤1 p.D` and `=1 p.D`
  are violated. With both values outside `D`, `≤1 p.D` holds, and `=1 p.D` is satisfiable with a
  third value. `¬≥2 p.D` is `≤1 p.D`.
- **Guard** (#741, head 4be77e55):
  - `scripts/gen/oracle.py`'s `name_intersections` names every `DataIntersectionOf` as a fresh
    datatype with its `DatatypeDefinition` (innermost first) before HermiT sees a single-oracle
    case. That rewrite is exact in OWL 2.
  - A single-oracle cache record without `intersections_named` counts as stale and is re-run.
  - `scripts/gen/run.py`'s self-test pins the rewrite, including that a file without an
    intersection stays byte-identical.
  - The tier-H fixtures were re-adjudicated the same way: 51 rows, 0 differ
    (`~/rustdl/sweeps/assurance/722/pr4/hrecheck/recheck.out`).
- **Found.** #741 (#722 PR4), 2026-12-16, on the controls for the #742 canaries
  (`~/rustdl/sweeps/assurance/722/pr4/i742/`). Status: reported upstream (km).

### H2. `≤n` / `=n` over a `DataUnionOf` of enumerations: under-report

- **Example** (*illustrative*, the shape the record names; this ABox spelling was not run):
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/h2>
  Declaration(DataProperty(:p)) Declaration(NamedIndividual(:i))
  ClassAssertion(DataMaxCardinality(1 :p DataUnionOf(DataOneOf("1"^^xsd:integer) DataOneOf("2"^^xsd:integer))) :i)
  DataPropertyAssertion(:p :i "1"^^xsd:integer)
  DataPropertyAssertion(:p :i "2"^^xsd:integer)
  )
  ```
- **Wrong vs right.** HermiT: satisfiable. Right: inconsistent, since 1 and 2 are two distinct
  values in the union and `≤1` allows one. Konclude and JFact are right on `≤n`/`=n`.
  - This was the first HermiT under-report recorded in the project.
  - The discriminating control: HermiT decides the identical hand-written
    `DataOneOf("1" "2")` correctly, so it can do the reasoning and does not see through the
    `DataUnionOf` in a `≤`/`=` position.
  - H1 has the same signature for `DataIntersectionOf`.
- **Guard.** Name the operator before citing a peer (K6 is the mirror image).
- **Found.** The data-union cardinality fix. Source: `docs/claude-md-history.md` (search "the
  first `HermiT` under-report").

### H3. `xsd:pattern` read as brics syntax, not XSD

- **Shape.** HermiT passes the raw pattern string to `dk.brics.automaton.RegExp`
  (`RDFPlainLiteralPatternValueSpaceSubset.getPatternAutomaton`). In that syntax:
  - `\d`, `\i` and `\c` are literal letters, not character classes;
  - `& ~ # @ < > "` are operators;
  - `.` matches any UTF-16 code unit.
- **Example.** In `xsd:pattern "\d"`, XSD matches the Arabic-Indic digit U+0663 (`\d` is Unicode
  Nd), but brics matches only the letter `d`. `"a#b"` is a literal match in XSD and an operator in
  brics.
- **Wrong vs right.** HermiT disagrees with the XSD answer on **24 of 51** known cases. Xerces and
  an XSD 1.1 engine agree with the spec on all 51.
- **Guard.**
  - A HermiT disagreement on a pattern that uses XSD escapes is not evidence against rustdl.
  - In #741 the generator draws patterns only from the brics ∩ XSD subset: literals, positive
    classes over `{a,b,c}`, `* + ? {m} {m,n}`, `|`, groups, and ASCII values. The `gen.py`
    self-test fails if `.` enters the atoms.
- **Found.** #722, 2026-12-15. Source: `~/rustdl/sweeps/bugfix/722/oracle/README.md` (the
  51-case table and the Xerces reference); the #741 PR description.

### H4. The derived string types: incomplete

- **Shape.** HermiT misses `xsd:NMTOKEN ⊑ xsd:token`, "and others", among the derived string
  types (`scripts/gen/README.md:214` on #741's branch, citing #733).
- *Unverified*: which other derived-type entailments it misses; no case file or count is recorded
  here.
- **Guard.** The `data_string` profile does not draw the derived types.
- **Found.** #733; recorded in #741's `scripts/gen/README.md`.

### H5. The CLI exits 0 on parse failures and exceptions

- **Shape.** `org.semanticweb.HermiT.cli.CommandLine -c -o out` exits 0 and leaves an empty or
  missing taxonomy in two cases:
  - when it cannot parse the input ("It all went pear-shaped … Could not parse");
  - when it throws, e.g. `IllegalArgumentException: … not regular`.

  An all-satisfiable ontology with no hierarchy also gives an empty file, so the exit code and
  the output file cannot tell a failure from a result.
- **Example.** `owl_dl_core::convert_back` writes ⊤ and ⊥ as an empty `ObjectIntersectionOf()` /
  `ObjectUnionOf()`, which the OWL API rejects. In #671 PR 2, 110 of 147 conservative-extension
  rows were vacuous this way (`~/rustdl/sweeps/bugfix/671/pr2/pr-body.md`;
  `cx/vacuous/out-ore/*.herr`).
- **Guard.**
  - Grep HermiT's stderr for "could not parse", "pear-shaped" and "Exception in thread", and count
    a hit as an error. `InconsistentOntologyException` is the one exception that means
    inconsistent (`scripts/gen/oracle.py` reads it that way).
  - Score over the classes declared in the input, not the ones HermiT names.
- **Found.** #671 PR 2, 2026-12-07.

### H6 (candidate). `≥2` over a timezone-less one-instant `dateTime` range: HermiT says satisfiable

A defect **candidate**, not confirmed: the argument below rests on one inference (see the caveat).

- **Example** (`~/rustdl/sweeps/assurance/722/pr4/i742/ctl2/dt-facet-notz-min2.ofn`, same header as
  H1):
  ```
  SubClassOf(:A DataMinCardinality(2 :p DatatypeRestriction(xsd:dateTime xsd:minInclusive "2020-01-01T00:00:00"^^xsd:dateTime xsd:maxInclusive "2020-01-01T00:00:00"^^xsd:dateTime)))
  ClassAssertion(:A :i)
  ```
- **Wrong vs right.** HermiT: consistent (`hermit-ctl2.out`). Right, on the reading of OWL 2's
  time-instant rules (§4.7):
  - A value with a timezone offset "is not equal" to a timezone-less one. Order between the two
    kinds follows the ±14 h rule (the `T2low`/`T2high` bounds), so no offset value can be
    proven ≥ and ≤ the timezone-less `t` at once.
  - So the range `[t, t]` holds the single timezone-less value `t`. `≥2 p.[t, t]` is
    unsatisfiable, and the KB is inconsistent.
  - The control `dt-facet-notz-min1` (`≥1`) is consistent for HermiT, as it should be.
- **Caveat.** That timezone-less values are ordered among themselves by plain comparison, so that
  `[t, t]` contains only `t`, is an inference from §4.7, not a sentence in it.
- **Guard.** None yet. rustdl's answer on this control was not run for this register.
  `parse_datetime` (`crates/owl-dl-core/src/data_axioms.rs`) reads timezone-less `dateTime`
  literals as component tuples, so rustdl should decide the case. That is from reading the code,
  *unverified* by a run.
- **Found.** #741, 2026-12-16 (`i742/hermit-ctl2.out`); the §4.7 reading is the manager's.
  Status: candidate. Whether km's upstream report covers it is not recorded.

---

### H7. Midnight rollover and sub-millisecond dateTime identity (#773)

The #773 review found two HermiT identity discrepancies under a functional
data property. HermiT distinguished `2026-01-01T24:00:00` from the following
midnight despite treating the facet bounds as equal. Konclude agreed with
the rollover. HermiT also accepted two distinct fractions (`.5Z` and
`.5000001Z`) on the same second. Keep the fractional digits beyond
milliseconds. Trailing zeroes alone do not change the value.

See [XSD dateTime](https://www.w3.org/TR/xmlschema11-2/#dateTime),
[OWL 2 §4.7](https://www.w3.org/TR/owl2-syntax/#Time_Instants) and
`crates/owl-dl-reasoner/tests/datetime_lexical.rs`.

### H8. Strict float facets beyond the endpoints

**Reproduction for H8–H10.** During the RustDL datatype review on 2026-12-20,
we ran HermiT 1.4.5.456 from ROBOT v1.9.11 on Java 21 with
`java -cp robot.jar org.semanticweb.HermiT.cli.CommandLine -k FILE.ofn`.
The examples use a forced data witness to distinguish an empty range from
an unused property. Files are in [scripts/gen/fixtures](../../scripts/gen/fixtures/).
The results apply to the tested spellings and version. Upstream status is unknown.

```ofn
ClassAssertion(DataSomeValuesFrom(:p
  DatatypeRestriction(xsd:float xsd:minExclusive "INF"^^xsd:float)) :a)
```

HermiT reports satisfiable for this case and for the symmetric
`xsd:maxExclusive "-INF"^^xsd:float`. Both are inconsistent. No float lies
strictly above positive infinity or below negative infinity. NaN cannot
satisfy an ordered comparison. Changing each bound to inclusive admits its
endpoint and HermiT correctly reports satisfiable. As a finite control,
`minExclusive "3.4028235E38"^^xsd:float` admits positive infinity.

**Guard.** Check endpoint inclusivity directly before accepting a peer witness.
See [XSD 1.1 float](https://www.w3.org/TR/xmlschema11-2/#float) and
[OWL 2 floating-point numbers](https://www.w3.org/TR/owl2-syntax/#Floating-Point_Numbers).

**rustdl on H8 (main at 8dc30c02).** rustdl also answers `consistent: true` here, but it reports the restriction in `dropped` (`ClassAssertion: unsupported data range`) and `completeness_guaranteed: false`, so its miss is signalled. HermiT and rustdl agreeing on H8 is therefore **not** evidence that "consistent" is right.

**Impact on the net (#363).** No fixture in `tests/soundness-net/` uses an infinite float bound today. If one is added with HermiT as the oracle (tier A or H), HermiT's "consistent" would be a false negative oracle, and a correct rustdl "inconsistent" would score as an FP. Adjudicate infinite strict bounds by hand.

### H9. Explicit plus sign on positive float infinity

```ofn
ClassAssertion(DataSomeValuesFrom(:p DataOneOf("+INF"^^xsd:float)) :a)
```

HermiT throws `MalformedLiteralException` (exit 1). The ontology is consistent.
[XSD 1.1](https://www.w3.org/TR/xmlschema11-2/#float) maps both `+INF` and
`INF` to positive infinity. Removing just the plus sign gives HermiT's
satisfiable verdict. Keep the original spelling for lexical tests and classify
the exception as a peer failure. It provides no consistency verdict.

**rustdl.** rustdl accepts `"+INF"` and answers `consistent: true`, which is correct.

**Impact on the net (#363).** A HermiT exception yields no oracle row. `scripts/gen/oracle.py` must treat it as a peer failure, not as "consistent".

### H10. Positive infinity as a witness strictly above itself

```ofn
ClassAssertion(DataSomeValuesFrom(:p DataIntersectionOf(
  DataOneOf("INF"^^xsd:float)
  DatatypeRestriction(xsd:float xsd:minExclusive "INF"^^xsd:float))) :a)
```

HermiT reports satisfiable. The singleton forces the very endpoint excluded
by the strict facet, so the ontology is inconsistent. This isolates an explicit
witness for the H8 discrepancy. It does not establish a separate root cause.

Replacing both occurrences of `INF` with `2` correctly gives
`InconsistentOntologyException`. Keeping `INF` and switching to
`minInclusive` correctly gives satisfiable. Switching to `maxExclusive`
at `INF` correctly gives inconsistent. For singleton intersections, compare
the sole value against the bound directly and keep the finite control.

**rustdl.** As for H8, rustdl answers `consistent: true` with the restriction in `dropped` and `completeness_guaranteed: false`: a signalled miss, not a contrast.

**Impact on the net (#363).** As for H8.

### H11. Opposite assertions on integer and decimal aliases

The #790 review found this case. With HermiT 1.4.5.456 from ROBOT v1.9.11
on Java 21, run the following from the repository root with ROBOT on the classpath.

```sh
java -cp robot.jar org.semanticweb.HermiT.cli.CommandLine -k scripts/gen/fixtures/hermit-h11-integer-decimal.ofn
```

```ofn
DataPropertyAssertion(:p :i "3"^^xsd:integer)
NegativeDataPropertyAssertion(:p :i "3.0"^^xsd:decimal)
```

HermiT reports that owl:Thing is satisfiable. The ontology is inconsistent.
The integer value space is a subset of the decimal value space. Both literals
denote 3, so the second assertion forbids the very pair that the first requires.

Changing the negative literal to `"3"^^xsd:integer` produces
`InconsistentOntologyException`. Changing it to `"4.0"^^xsd:decimal`
leaves owl:Thing satisfiable, as expected. For this shape, compare the exact
numeric values before treating HermiT's consistency verdict as a reference.

**rustdl.** rustdl answers `consistent: false`, which is correct, on main before and after #790. This is a true contrast: HermiT is wrong and rustdl is right.

**Impact on the net (#363).** Integer/decimal shapes are already adjudicated with HermiT, because Konclude is wrong there (K5). For this shape that guard is not enough: a HermiT-only oracle row for a NegativeDataPropertyAssertion across integer/decimal aliases would score rustdl's correct answer as an FP. Compare the values by hand.
Upstream status is unknown.

### H12. Universal over the inverse of a declared inverse (#815)

In `review-815/can/c04c_t2_inverse_reader.ofn` (git ref
`refs/archive/heads/fixtures/codex-815`; fetch with
`git fetch origin refs/archive/heads/fixtures/codex-815`),
HermiT reports no unsatisfiable class. The control `c01_lp3.ofn` uses
`∀t2.D` directly and HermiT reports P, Q and X unsatisfiable.
Declaring `InverseObjectProperties(:t2 :t2i)` and spelling the restriction
`∀(t2i)⁻.D` preserves its meaning. Konclude (Fable's review) and rustdl
report all three unsatisfiable in both forms.

Every X forces an a-edge to P, then r to X and r to Z. The inclusions
a ∘ r ⊑ t and t ∘ r ⊑ t2 force a t2-edge to that Z, which must therefore
be D, contradicting disjointness. P requires an X and Q requires a P.
Removing disjointness restores satisfiability. Exclude these three HermiT
answers when counting false positives.

### H13. A nested chain role also used inversely in another inclusion (#823)

HermiT handles the plain nested chain in this control. It misses the
clash when another inclusion uses the inverse of the derived non-simple
role. See `review-823/h13/min3_inv.ofn` on branch `fixtures/codex-823`.

```text
SubObjectPropertyOf(ObjectPropertyChain(:r0 :r0) :r1)
SubObjectPropertyOf(ObjectPropertyChain(:r0 :r1) :r2)
SubObjectPropertyOf(ObjectPropertyChain(ObjectInverseOf(:r2) :r0) :r3)
SubClassOf(:A ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r0 :B))))
SubClassOf(:A ObjectAllValuesFrom(:r2 :E))
DisjointClasses(:B :E)
```

The last two r0 steps imply r1. The first step followed by r1 implies
r2, so the B endpoint must also be E. Hence A is unsatisfiable.
HermiT via ROBOT 1.9.11 reports no unsatisfiable classes. Removing only
the third axiom makes it report A unsatisfiable. That axiom cannot undo
the clash. Konclude confirmed the defect in the #823 review.

In the same directory, HermiT misses C0–C4 in `g815324.ofn` and C3 in
`g815530.ofn`. Adding the entailed r0 ∘ r0 ∘ r0 ⊑ r2 alone suffices in
both cases (`g815324_plus.ofn` and `g815530_plus3only.ofn`).

A second small example, found in the #829 review, needs no nested existential:

```text
SubObjectPropertyOf(ObjectPropertyChain(:r ObjectInverseOf(:r)) :p1)
SubObjectPropertyOf(ObjectPropertyChain(:p1 :r) :q2)
SubObjectPropertyOf(ObjectInverseOf(:q2) :p2)
SubClassOf(:A ObjectSomeValuesFrom(:r :B))
SubClassOf(:B ObjectAllValuesFrom(:p2 :C))
DisjointClasses(:A :C)
```

Take x in A with an r-successor y in B. Then p1(x,x), q2(x,y) and p2(y,x),
so x is in C and A is unsatisfiable. HermiT finds A satisfiable. KM 1.7.0,
Konclude and rustdl find it unsatisfiable. With
`InverseObjectProperties(:p2 :q2)` in place of the third axiom, HermiT
finds it too.

### H14. A chain into one of two equivalent roles: under-report

- **Example** (`scripts/gen/fixtures/hermit-h14-equivalent-chain-targets.ofn`):
  ```
  SubObjectPropertyOf(ObjectPropertyChain(:r0 :r0) :r1)
  SubObjectPropertyOf(ObjectPropertyChain(:r2 :r2 :r0) :r3)
  EquivalentObjectProperties(:r3 :r1)
  SubClassOf(:C2 ObjectSomeValuesFrom(:r0 :C1))
  SubClassOf(:C1 ObjectSomeValuesFrom(:r0 :C0))
  SubClassOf(ObjectSomeValuesFrom(:r3 :C0) :C1)
  ```
- **Wrong vs right.** `C2 ⊑ C1` is entailed. For `x ∈ C2` there are `r0(x, y)` with `y ∈ C1` and
  `r0(y, z)` with `z ∈ C0`. The first chain gives `r1(x, z)`, the equivalence gives `r3(x, z)`, so
  `x ∈ ∃r3.C0 ⊑ C1`. HermiT does not report it. Konclude, KM v170 and rustdl do.
- **Controls.** HermiT reports `C2 ⊑ C1` when the second chain (over `r2`, which the proof does not
  use) is removed, and when the equivalence is weakened to `SubObjectPropertyOf(:r1 :r3)`.
- **Guard.** As H12: exclude the answer by hand. Do not read HermiT's silence as a non-entailment.
- **Found.** PR #841 review, generated file `g1659` (20 axioms), shrunk to 6 on 2026-12-26.
  Status: reproduced locally; not reported from here.

### H15. An individual asserted to be one of two others: false types (#902)

```
Declaration(Class(:E))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) Declaration(NamedIndividual(:c))
ClassAssertion(:E :c)
ClassAssertion(ObjectOneOf(:a :b) :c)
```

- `isEntailed(ClassAssertion(:E :a))` is true. It is not entailed: `c` can be `b`. With
  `ClassAssertion(ObjectComplementOf(:E) :a)` added, HermiT says consistent.
- Found by the #902 fuzz, where it gave 32 facts too many in the first 3,000 ontologies.
  Confirm a type that needs such an assertion by adding its negation and asking for
  consistency.
- The type query can also under-report, without a `ObjectOneOf`. In one fuzz case HermiT
  gives `c : C` and `C ⊑ B`, but not `c : B`. With `c : ¬B` added it says inconsistent.

### H16. A chain or transitive role that goes through an inverse

- **Example A** (`scripts/gen/fixtures/hermit-h16-chain-through-inverse.ofn`):
  ```
  InverseObjectProperties(:r1 :r0) TransitiveObjectProperty(:r2)
  SubObjectPropertyOf(ObjectPropertyChain(:r2 ObjectInverseOf(:r2)) :r1)
  SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r0) ObjectIntersectionOf(:C3 :C7)) :C3)
  SubClassOf(:C3 :C0)
  EquivalentClasses(:C7 ObjectIntersectionOf(:C3 ObjectSomeValuesFrom(:r2 :C1)))
  EquivalentClasses(:C3 ObjectIntersectionOf(:C6 ObjectSomeValuesFrom(ObjectInverseOf(:r2) :C2)))
  DisjointClasses(:C0 ObjectSomeValuesFrom(:r2 ObjectSomeValuesFrom(:r0 :C7)))
  ```
- **Wrong vs right.** `C7` is empty. Let `x ∈ C7`. It has an `r2`-successor `y`, and as `C7 ⊑ C3`
  an `r2`-predecessor `z`. From `x r2 y r2⁻ x` the chain gives `r1(x, x)`, so `r0(x, x)`. By
  transitivity `r2(z, y)`, so `z r2 y r2⁻ x` gives `r1(z, x)`. So `z ∈ ∃r0⁻.(C3 ⊓ C7) ⊑ C3 ⊑ C0`,
  and `z ∈ ∃r2.∃r0.C7`, which is disjoint with `C0`. HermiT says `C7` is satisfiable.
- **Example B** (`scripts/gen/fixtures/hermit-h16-transitive-through-inverse.ofn`): HermiT does not
  report `C7 ⊑ C4` and `C7 ⊑ C8`.
  ```
  InverseObjectProperties(:r0 :r2) InverseObjectProperties(:r1 :r3)
  SubObjectPropertyOf(:r1 :r2) TransitiveObjectProperty(:r1)
  SubClassOf(:C7 ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(:r1 :C7)))
  SubClassOf(:C7 ObjectAllValuesFrom(:r0 :C4)) SubClassOf(ObjectSomeValuesFrom(:r0 :C7) :C4)
  SubClassOf(:C4 :C8) SubClassOf(:C8 ObjectAllValuesFrom(:r3 :C7))
  SubClassOf(:C8 ObjectSomeValuesFrom(:r3 :C5))
  ```
  Let `x ∈ C7`, `r0(x, y)`, `r1(y, z)`, `z ∈ C7`. Then `y ∈ C4 ⊑ C8`, so `r3(y, w)` with `w ∈ C7`,
  so `r1(w, y)`, and `r1(w, z)` by transitivity. `r1 ⊑ r2 = r0⁻` gives `r0(z, w)`, so `z ∈ C4 ⊑ C8`.
  From `r3(z, y)`, `y ∈ C7`. So `x ∈ ∃r0.C7 ⊑ C4 ⊑ C8`.
- **Peers.** rustdl (the full search) reports all three. KM v170 reports A, and misses B in this
  form, but reports it in the unshrunk file.
- **Found** by random ontologies against `RUSTDL_SAT_INVERSE=1`. **Status:** reproduced locally.

### H17. DL-safe rules: an inconsistency missed on some runs

- **Example** (`scripts/gen/fixtures/hermit-h17-rules-missed-inconsistency.ofn`, three rules). The
  axioms that make it inconsistent:
  ```
  EquivalentClasses(:A5 :A3)          EquivalentClasses(:A1 :A5)
  SubClassOf(:A1 :A2)
  SubClassOf(ObjectIntersectionOf(:A5 :A2) :A3)
  DisjointClasses(:A2 :A3)
  SubClassOf(ObjectAllValuesFrom(:r1 ObjectMaxCardinality(2 :r1 :A5)) :A3)
  ```
- **Wrong vs right.** The ontology is inconsistent.
  - `A5 ≡ A1 ⊑ A2`, so `A5 = A5 ⊓ A2 ⊑ A3`. `A2` and `A3` are disjoint, so `A5` is empty. So
    `A3` is empty.
  - With `A5` empty, `≤2 r1.A5` holds everywhere, so `∀r1.≤2 r1.A5` does too. Then every element
    is in `A3`.
  - A domain is never empty. Contradiction.

  The rules are not needed for this. Rules only add constraints, so they cannot restore a model.
- **HermiT.** 1.4.5.456 is not stable on this file. On 2026-12-28 one `-c` run wrote a class
  hierarchy (`A1 ≡ A3 ≡ A5`, `A3 ⊑ A2`, so consistent). The next 87 `-c` runs and 4 `-k` runs said
  inconsistent. The cause is not established.
- **Controls.** Without the rules, and with any one or two of them, HermiT said inconsistent (at
  most two runs each). With an intermittent defect, that does not show which rules are needed.
- **Peers.** KM v1.7.0 reports it inconsistent. So does rustdl (binaries that skip the rules and
  one that reads them).
- **Guard.** Do not take a HermiT `consistent` on an ontology with rules from one run.
- **Found.** Review of the SWRL branch, 2026-12-28. Status: reproduced locally; not reported from
  here.

### H18. A DL-safe rule hides an impossible minimum over a nominal

- **Example** (`scripts/gen/fixtures/hermit-h18-rule-min-nominal.ofn`):
  ```
  ClassAssertion(ObjectMinCardinality(2 :r2 ObjectOneOf(:i1)) :i0)
  DLSafeRule(Body(ClassAtom(:A7 Variable(<urn:swrl:var#x>))
                  ObjectPropertyAtom(:r0 Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#y>)))
             Head(ObjectPropertyAtom(:r1 :i1 Variable(<urn:swrl:var#x>))))
  ```
- **Wrong vs right.** `{i1}` has one element, so `i0` cannot have two different `r2`-successors in
  it. The ontology is inconsistent. HermiT 1.4.5.456 says consistent (12 of 12 `-c` runs). The rule
  cannot change the verdict, since it only adds a constraint.
- **Controls.** HermiT says inconsistent without the rule, and with the rule replaced by
  `A7(x) → A7(x)`.
- **Peers.** KM v1.7.0 and rustdl report it inconsistent. KM v0.23.2 (`44d86fa`) reports it
  inconsistent with the rule and consistent without it.
- **Guard.** Check a minimum over `ObjectOneOf` by counting the individuals.
- **Found.** 2026-12-28. Status: reproduced locally; not reported from here.

### H19. Transitivity written through a declared inverse: wrong `inconsistent`

- **Example** (`scripts/gen/fixtures/hermit-h19-false-inconsistency.ofn`):
  ```
  InverseObjectProperties(:r0 :ir0)
  SubObjectPropertyOf(ObjectPropertyChain(ObjectInverseOf(:ir0) :r0) ObjectInverseOf(:ir0))
  SymmetricObjectProperty(:r1)
  SubClassOf(ObjectOneOf(:a) ObjectSomeValuesFrom(ObjectInverseOf(:r1) :C0))
  SubClassOf(ObjectSomeValuesFrom(:ir0 :C2) :C3)
  DisjointClasses(:C1 :C3)
  SubClassOf(:C0 ObjectSomeValuesFrom(:r0 ObjectAllValuesFrom(:ir0 :C2)))
  SubClassOf(ObjectSomeValuesFrom(:r1 :C0) :C0)
  SubClassOf(:C2 ObjectSomeValuesFrom(:r1 :C1))
  ```
- **Wrong vs right.** The ontology is consistent. Take two elements `a`, `z` with
  `r0 = {(a, a), (z, a)}`, `ir0` its converse, `r1` all four pairs, `C0 = C2 = {a, z}`,
  `C1 = {z}` and `C3 = {a}`.
  - `r0` is transitive, which is all the chain says, since `ir0⁻ = r0`.
  - Only `a` has an `r0`-predecessor, and `a` is in `C3`.
  - Every `r0`-predecessor of `a` is in `C2`, and both elements have the `r0`-successor `a`.
  - Both elements have the `r1`-neighbour `z` in `C1`.

  `rustdl finite-model` finds and checks such a model.
- **HermiT.** 1.4.5.456 says inconsistent (3 of 3 runs). With the chain written as `r0 ∘ r0 ⊑ r0`
  it says consistent.
- **Profile.** The chain may be outside OWL 2 DL as written: KM v2.1.3 rejects the original file as
  irregular. HermiT accepts it without a warning.
- **Peers.** rustdl says consistent. KM v2.1.3 says consistent when the chain is written as
  `r0 ∘ r0 ⊑ r0`.
- **Guard.** Do not take a HermiT `inconsistent` as proof on chains written through inverses.
- **Found.** Review of the inverse-roles branch, 2026-12-28. Status: reproduced locally; not
  reported from here.

### H20. `≤1` over a union of overlapping data ranges: unsatisfiable class missed

- **Shape.** A class needs two values in a range, and at most one value in a `DataUnionOf` that
  contains that range. The union's members are integer ranges that overlap.
- **Example:**
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/h20>
  Declaration(Class(:A))
  Declaration(DataProperty(:d))
  SubClassOf(:A DataMinCardinality(2 :d DatatypeRestriction(xsd:integer xsd:maxInclusive "3"^^xsd:integer)))
  SubClassOf(:A DataMaxCardinality(1 :d DataUnionOf(
    DatatypeRestriction(xsd:integer xsd:minExclusive "0"^^xsd:integer)
    DatatypeRestriction(xsd:integer xsd:maxInclusive "3"^^xsd:integer))))
  )
  ```
- **Wrong vs right.** HermiT 1.4.5.456: `:A` is satisfiable. Right: `:A` is unsatisfiable.
  - An instance of `:A` has two different `d` values that are integers `≤ 3`.
  - Both values are in the union, because `≤ 3` is one of its members.
  - So it has two values in the union, and at most one is allowed.
  - rustdl says unsatisfiable.
- **Also wrong** with `DataUnionOf(xsd:integer xsd:nonNegativeInteger)` as the union.
- **Controls.** With `xsd:integer`, or with the `≤ 3` range alone, in place of the union, HermiT
  reports `:A` unsatisfiable.
- **Smallest form, two told values:**
  ```
  SubClassOf(:B DataHasValue(:p "0"^^xsd:integer))
  SubClassOf(:B DataHasValue(:p "2"^^xsd:integer))
  SubClassOf(:B DataMaxCardinality(1 :p DataUnionOf(
    xsd:integer DatatypeRestriction(xsd:integer xsd:maxExclusive "3"^^xsd:integer))))
  ```
  HermiT: `:B` is satisfiable. Right: unsatisfiable, because 0 and 2 are two different integers and
  both are in the union. With `xsd:integer` in place of the union, HermiT reports it unsatisfiable.
- **Seen again** on 2026-12-29 and 30 in four larger generated files, also with `=1` and `=2` over
  the union and with the `≤1` inside `owl:Thing ⊑ C ⊔ …`. In each of the four, HermiT gives the
  right answer for that class when the union is replaced by the member that covers it.
- **Related.** H2 is the same direction over a union of enumerations.
- **Guard.** Check such a case by hand before reading HermiT's "satisfiable". No fixture is
  stored.
- **Found.** 2026-12-29, in the review of #914, on two generated files. The example above was
  reduced by hand and run on HermiT and on rustdl `main` at `edf72f78`. Status: reproduced
  locally; not reported from here.

### H21. A rule with an empty head is ignored: wrong `consistent`

- **Example:**
  ```
  Prefix(:=<http://e/>)
  Ontology(<http://e/h21>
  Declaration(Class(:C))
  Declaration(NamedIndividual(:i))
  ClassAssertion(:C :i)
  DLSafeRule(Body(ClassAtom(:C Variable(<urn:swrl#x>))) Head())
  )
  ```
- **Wrong vs right.** HermiT: consistent. Right: inconsistent. The SWRL submission says that an empty
  consequent is trivially false, so the body must not hold for any binding. `x = :i` satisfies it.
  rustdl says inconsistent.
- **Control.** With `ClassAtom(owl:Nothing Variable(<urn:swrl#x>))` as the head, HermiT says inconsistent.
- **Guard.** Before comparing with HermiT, write an empty head as `owl:Nothing`.
- **Found.** Random rule files, 2026-12-30. Status: reproduced locally; not reported from here.

### H22. `sameAs(x,x) → differentFrom(x,x)`: wrong `consistent`

- **Example:**
  ```
  Prefix(:=<http://e/>)
  Ontology(<http://e/h22>
  Declaration(Class(:C))
  Declaration(NamedIndividual(:i))
  ClassAssertion(:C :i)
  DLSafeRule(
    Body(SameIndividualAtom(Variable(<urn:swrl#x>) Variable(<urn:swrl#x>)))
    Head(DifferentIndividualsAtom(Variable(<urn:swrl#x>) Variable(<urn:swrl#x>))))
  )
  ```
- **Wrong vs right.** HermiT: consistent. Right: inconsistent. Every individual is the same as itself,
  so the body holds for `x = :i`, and the head then says that `:i` differs from itself. rustdl says
  inconsistent.
- **Controls.** HermiT says inconsistent with `ClassAtom(:C x)` as the body and the same head, and
  with the same body and `ClassAtom(owl:Nothing x)` as the head. So it needs both parts.
- **Found.** Random rule files, 2026-12-30. Status: reproduced locally; not reported from here.

### H23. Positive and negative zero counted as one value

- **Shape.** `"+0"` and `"-0"` of `xsd:float`, or `"0.0"` and `"-0.0"` of `xsd:double`, under a
  functional data property or an at-most bound.
- **Example** (the ontology of the OWL 2 specification, section 4.2):
  ```
  Prefix(:=<http://e/>)
  Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
  Ontology(<http://e/h23>
  Declaration(DataProperty(:p))
  Declaration(NamedIndividual(:i))
  DataPropertyAssertion(:p :i "+0"^^xsd:float)
  DataPropertyAssertion(:p :i "-0"^^xsd:float)
  FunctionalDataProperty(:p)
  )
  ```
- **Wrong vs right.** HermiT: consistent. Right: inconsistent. The specification says that the two
  zeros are equal but not identical, that equality is used only for facets, and that cardinality
  therefore counts two values. It names this ontology inconsistent. rustdl says inconsistent.
- **Also wrong** with `"0.0"^^xsd:double` and `"-0.0"^^xsd:double`, and on a class:
  `DataHasValue` of both beside `DataMaxCardinality(1 :p)` stays satisfiable.
- **Controls.** With `"1"^^xsd:float` in place of `"-0"`, HermiT says inconsistent. HermiT does keep
  the zeros apart elsewhere: `DataPropertyAssertion(:p :i "0.0"^^xsd:double)` with
  `NegativeDataPropertyAssertion(:p :i "-0.0"^^xsd:double)` is consistent, as it should be.
- **Found.** 2026-12-30. Status: reproduced locally; not reported from here.

### HermiT note: rules over chains and transitive properties (documented limit)

Not listed as a defect, because HermiT does not claim it. Its
[project page](https://www.cs.ox.ac.uk/isg/tools/HermiT/) says that reasoning with DL-safe rules is
incomplete if the ontology has property chains or transitivity axioms and such properties are used in
rule bodies.

- **Example:**
  ```
  SubObjectPropertyOf(ObjectPropertyChain(:r :r) :s)
  ObjectPropertyAssertion(:r :i :i)
  DLSafeRule(Body(ObjectPropertyAtom(:s Variable(<urn:swrl#x>) Variable(<urn:swrl#x>)))
    Head(ClassAtom(owl:Nothing Variable(<urn:swrl#x>))))
  ```
- HermiT: consistent. Right: inconsistent, because `r(i,i)` and `r(i,i)` give `s(i,i)`, so the body
  holds for `x = :i`. rustdl says inconsistent. With `SubObjectPropertyOf(:r :s)` in place of the
  chain, HermiT says inconsistent.
- The same happens with `TransitiveObjectProperty(:r)`, `r(i,j)`, `r(j,i)` and the body `r(x,x)`.
- **Guard.** Do not read HermiT's "consistent", or a missing entailment, as an answer where a rule
  body uses a chain or transitive property, or a property above one.

## KM

KM `v170`, also written v1.7.0 (commit `b576a3a`, `~/rustdl/peers/km/km-v170-b576a3a/km classify --route auto`).

KM v2.1.3 (released 2026-12-27, `~/rustdl/peers/km/km-v213-d9ca3f7/km`) answers all three examples below
correctly (checked on 2026-12-28). Its release notes list many more corrected answers, so use v2.1.3 or
later as a peer, not v1.7.0.

Note, not a defect: in 5 runs on this machine (2026-12-29), KM 2.1.4 did not finish full Uberon
within 36 to 40 GB of memory.

### KM1. A range axiom beside a recursive chain: false subsumption

- **Example** (`scripts/gen/fixtures/km-range-recursive-chain.ofn`):
  ```
  SubObjectPropertyOf(ObjectPropertyChain(:r0 :r0 :r3) :r3)
  ObjectPropertyRange(:r5 :C3)
  SubClassOf(:C1 ObjectSomeValuesFrom(:r0 :C1))
  SubClassOf(ObjectSomeValuesFrom(:r3 :C3) :C2)
  SubClassOf(:C1 :C3)
  ```
- **Wrong vs right.** KM reports `C1 ⊑ C2`. It is not entailed. The one-element model `x` with
  `r0 = {(x, x)}`, `r3` and `r5` empty, `C1 = C3 = {x}` and `C2` empty satisfies every axiom.
  HermiT, Konclude and rustdl do not report it.
- **Controls.** KM drops the subsumption without the range axiom (on the unrelated role `r5`),
  without the chain, or with the shorter chain `r0 ∘ r3 ⊑ r3`. The older builds `v0211`
  (`4eb5832`) and `v0232` (`44d86fa`) answer correctly.
- **Guard.** Do not take KM `v170` as the only judge on recursive chains.
- **Found.** PR #841 review, generated file `g2985`, shrunk on 2026-12-26. Status: reproduced
  locally; not reported from here.

### KM2. Converse, symmetric and sub-roles: false subsumption

- **Example** (`scripts/gen/fixtures/km-converse-roles-false-subsumption.ofn`):
  ```
  SubObjectPropertyOf(ObjectPropertyChain(:r2 ObjectInverseOf(:r3)) ObjectInverseOf(:r3))
  SubClassOf(:A5 ObjectUnionOf(:A1 ObjectAllValuesFrom(:r3 :A0)))
  InverseObjectProperties(:r1 :r0)
  SymmetricObjectProperty(:r3)
  SubClassOf(ObjectSomeValuesFrom(:r1 :A0) owl:Nothing)
  SubObjectPropertyOf(:r1 ObjectInverseOf(:r2))
  SubClassOf(ObjectAllValuesFrom(:r0 :A5) ObjectSomeValuesFrom(:r0 ObjectSomeValuesFrom(ObjectInverseOf(:r2) :A3)))
  SubObjectPropertyOf(ObjectPropertyChain(:r3 :r0) :r3)
  ```
- **Wrong vs right.** KM reports `A5 ⊑ A1`. It is not entailed. Take two elements `x`, `y` with
  `r0 = r2 = {(x, y), (y, y)}`, `r1` the converse of `r0`, `r3` empty, `A5 = {x}` and every other
  class empty.
  - Both chains and the symmetry hold, since `r3` is empty.
  - `x` satisfies `A5 ⊑ A1 ⊔ ∀r3.A0` through the second disjunct.
  - `∃r1.A0` is empty, since `A0` is. `r1 ⊑ r2⁻` holds, since `r2 = r0`.
  - The only `r0`-successor of `x` and of `y` is `y`, which is not in `A5`. So `∀r0.A5` is empty.
  - `x` is in `A5` and not in `A1`.
- **Peers.** HermiT, Konclude and rustdl do not report it. KM v0.23.2 rejects the file
  (`unsupported`).
- **Guard.** Do not take KM v1.7.0 as the only judge.
- **Found.** 2026-12-27, while testing the shared model. Status: reproduced locally; not reported
  from here.

### KM3. `DisjointUnion` with `owl:Thing`: wrong `inconsistent`

- **Example** (`scripts/gen/fixtures/km-disjoint-union-false-inconsistency.ofn`):
  ```
  DisjointUnion(:A2 ObjectComplementOf(:A1) owl:Thing)
  SubClassOf(ObjectComplementOf(:A0) ObjectAllValuesFrom(:r1 ObjectSomeValuesFrom(:r1 ObjectComplementOf(:A1))))
  SubObjectPropertyOf(ObjectPropertyChain(:r0 :r0 :r1) :r1)
  InverseObjectProperties(:r0 :r2)
  SubClassOf(:A1 ObjectSomeValuesFrom(ObjectInverseOf(:r0) :A0))
  SubClassOf(:A1 ObjectAllValuesFrom(:r1 ObjectComplementOf(:A0)))
  ```
- **Wrong vs right.** KM answers `CONSISTENT 0`. The ontology is consistent. Take one element `e`
  in `A0`, `A1` and `A2`, with `r0 = r2 = {(e, e)}` and `r1` empty.
  - `¬A1` and `⊤` are disjoint because `¬A1` is empty, and their union is `{e} = A2`.
  - `¬A0` is empty, so the second axiom holds. The chain holds, since `r1` is empty.
  - `r0` is its own converse here, so `r2` is its inverse.
  - `e` has the `r0`-predecessor `e` in `A0`, and no `r1`-successor.
- **Peers.** HermiT, Konclude, KM v0.23.2 and rustdl say consistent.
- **Guard.** As KM2.
- **Found.** 2026-12-27, while testing the shared model. Status: reproduced locally; not reported
  from here.

## Limits that are not defects

- **`ObjectHasSelf(owl:topObjectProperty)`: HermiT does not read it as `owl:Thing`, on input that
  is not OWL 2 DL.**
  - Example: `DisjointClasses(:A ObjectHasSelf(owl:topObjectProperty))` with
    `ClassAssertion(:A :i)`. By the Direct Semantics every element is related to itself by the top
    property, so this is inconsistent. HermiT 1.4.5.456 says consistent. In the TBox form,
    `SubClassOf(:A ObjectComplementOf(ObjectHasSelf(owl:topObjectProperty)))`, HermiT leaves `A`
    satisfiable.
  - `owl:topObjectProperty` is a composite (non-simple) property (OWL 2 Structural Specification
    §11.1), and `ObjectHasSelf` requires a simple one. So the input breaks a global restriction,
    and HermiT's answer is not a defect.
  - Control: with `ReflexiveObjectProperty(:r)` and `:r` in place of the top property, HermiT
    reports both (inconsistent, and `A` unsatisfiable).
  - KM v170 rejects the input. rustdl answers by the Direct Semantics.
  - Source: the #885 review's generated files `f00476` and `f01264`, shrunk on 2026-12-26.

- **A bare `rdf:langString` range: HermiT and rustdl diverge on an input that is not OWL 2
  DL.**
  - Example: `rv761/L3_lang_abox_plain.ofn` from the #761 review, `DataPropertyRange(:p
    rdf:langString)` plus `DataPropertyAssertion(:p :i "abc")`. HermiT says consistent and
    rustdl says inconsistent.
  - `rdf:langString` is reserved vocabulary and not in the OWL 2 datatype map (the map has
    `rdf:PlainLiteral`). So the input is not OWL 2 DL, and the Direct Semantics gives no
    answer. Neither verdict is a defect.
  - rustdl assumes the RDF 1.1 value space. That space is pairs of a string and a non-empty
    language tag (RDF 1.1 Concepts §3.3, RDF 1.1 Semantics §7), and it is disjoint from
    `xsd:string`, which `"abc"` belongs to. HermiT reads the type like `rdf:PlainLiteral`, which
    holds plain strings.
  - Konclude is not cited: it has no working control here. It says consistent even with an
    integer value (`rv761d` L3c).
  - rustdl counts every axiom using `rdf:langString` in `dropped` as `approximated
    (rdf:langString: …; RDF 1.1 value space assumed)`, so rustdl's answer is not certified.
  - Decision (Michel, 2026-12-20): keep the RDF 1.1 reading, flagged as approximated. It is the
    only reading a specification gives for `rdf:langString`; HermiT's plain-string reading has
    no specification behind it. Revisit if real ontologies hit it.
  - Source: the #761 review (Fable) and its delta check, 2026-12-20.

- **One instant written with two timezone offsets is two values, and HermiT counts it right.**
  - Per OWL 2 §4.7, `"2020-01-01T00:00:00Z"` and `"2020-01-01T01:00:00+01:00"` are "equal, but not
    identical", so a count sees two values.
  - HermiT says `≤1` over that instant, with both literals asserted, is inconsistent
    (`~/rustdl/sweeps/assurance/722/pr4/i742/ctl2/dt-offsets-max1.ofn`), and that `≥2` over
    `[Z, Z]` is satisfiable (`dt-facet-z-min2`). Both are right on this reading.
  - So is `dtz-min2` (H1's list), the same count over an inline intersection of the two bounds.
    Its stored expectation, inconsistent, predates this reading.
  - rustdl does not decide these cases. `parse_datetime` drops a `dateTime` literal with a
    timezone, and the axiom goes to `dropped` (signalled).
  - Source: the manager's §4.7 reading for #741; the controls in `hermit-ctl2.out`.

- **HermiT throws `UnsupportedDatatypeException` on some `xsd:date` shapes.** `xsd:date` is not in
  the OWL 2 datatype map, so a refusal is not a wrong answer. Which shapes:
  - It throws on the cross-datatype `date` × `dateTime` range/value probes, and on the `date` ×
    `date` one (`docs/known-limitations/dkey-numeric-buckets-are-not-disjoint.md`, the
    `date` / `dateTime` table).
  - It does reason about `xsd:date` in the enumeration probe K9 cites. That pair is
    discriminating (`docs/claude-md-history.md:1664-1669`).
  - Konclude accepts `xsd:date`. A `date` vs `dateTime` value question has no oracle
    (`docs/known-limitations/cross-family-data-counts.md`).
- **HermiT refuses out-of-profile input**, e.g. a restriction on a non-simple role, which OWL 2 DL
  forbids. Soundness-net tier P therefore has no oracle.
  - Source: `tests/soundness-net/MANIFEST.md`, *Tier P*.
- **`float` vs `double` silence from Konclude is real.** Konclude reports no relation between
  `∃h.{"1.0"^^xsd:float}` and `∃h.{"1.0"^^xsd:double}`, and the float-vs-float control shows it
  does report equivalence when it holds. The two classes are not equivalent; rustdl's old answer
  was the FP.
  - Source: `docs/claude-md-history.md` (search "FP FOUND AND FIXED 2026-08-01").

### XMLLiteral oracle availability (#774)

In the #774 review, HermiT through ROBOT failed during XMLLiteral initialization
because the classpath lacked `axiom-impl.jar`. This is a tooling failure and
supplies no verdict. Konclude also failed the nesting and equivalent empty-tag
controls on that host. Use the paired serialization and structure tests in
`w3c_769.rs` and record the classpath when repeating this comparison.

## Adding an entry

Give the oracle and version, the shape, a minimal inline example (stored as a fixture where
possible), the wrong and the right answer with the semantic argument, a discriminating control,
the guard, where it was found, and the status. If a claim has no record behind it, mark it
*unverified*. Peer-defect fixtures go in `scripts/gen/fixtures/` with a header saying they are an
oracle defect, not a rustdl finding.
