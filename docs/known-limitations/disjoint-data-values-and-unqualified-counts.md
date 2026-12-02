# Disjoint data properties: shared values compared exactly only within a bucket (#645)

**Status:** open, signalled, narrowed by the #645 residuals work (the capacity fold and the cross-bucket shared-value compare below). What remains are sound misses: a negative answer may be wrong, and every surface says so.

#645 counts an unqualified `≥n d` (n ≥ 2) against `d`'s data filters, and treats one value demanded on both members of a `DisjointDataProperties` pair as a clash. The shared-value check fires when both demands narrow to the **same single value**. Since the #645 residuals work it compares one canonical value per family: integers and decimals as one exact decimal (`1` = `1.0`), IEEE values by bit identity within float or within double (never a zero, never NaN), and dates and dateTimes by key, each across its point and enumeration buckets.

## What it does not compare

Decided since the residuals work (`unqualified_count_disjoint_dp.rs`, `UNSAT`): integer `1` against decimal `1.0` (`b_intdec`), and an IEEE, decimal, date or dateTime point against a one-member enumeration of the same value (`wb_fpset`). The rest stays a signalled miss: HermiT reads `C` unsat in each of these, and rustdl reads it satisfiable. Probes are in `~/rustdl/sweeps/wB/645/fable/`, and the residuals are pinned in `crates/owl-dl-reasoner/tests/unqualified_count_disjoint_dp.rs` (`residuals_are_not_certified`).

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

## Counts against the range's capacity: folded at conversion (decided)

The cases this section used to list are decided since the residuals work. Conversion folds a data count that the property's range cannot meet, or always meets, to `⊥` or `⊤` (`fold_data_capacity` in `convert.rs`, kill switch `RUSTDL_DKEY_CAPACITY_FOLD=0`). With `Range(d, xsd:boolean)`, `≥3 d` is `⊥` and `≤2 d` is `⊤`, wherever the count occurs: `DisjointClasses(C, ≤2 d)` (`f19`, `g05`), `B ≡ ¬A` with `A ≡ ≤2 d` (`f18`), `C ⊑ ¬(≤2 d ⊔ B)` (`f15d`), `C ⊑ ∃r.¬A` (`f25`), `f29`, a `DisjointUnion` (`g06`), a domain or range of `¬≤2 d` (`g07`, `g08`), a chain (`g09`), a range-borne qualified count (`f18d`, #651), the qualified chain, sub-role, domain and inverse family `b12`–`b15`, and the `ABox` count (issue shape 3, `ab_bool`, `u63`) under `classify`, `consistent` and `realize`. Each matches HermiT on rows, unsat classes and consistency.

- **The bound.** Every range axiom on `d` or on a super-property (each bounds `d` alone), never a sub-property's range, a local `∀`, or `owl:topDataProperty`. Only exact counts are used (booleans are two values; an IEEE zero member counts two, the safe side; string, language and plain `Top`, decimal and IEEE intervals, and keys over 64 values are not counted). A qualified `≥n d.K` is measured against the range values `K` admits, `0` when the value spaces are disjoint, or `K`'s own count.
- **Polarity.** `≥n` folds everywhere. `≤k` folds only where it occurs negatively, because the tableau's data pigeonhole reads a positive one (`⊤ ⊑ ≤2 d1` over a disjoint pair under `d1`, `d_r7_sup`). Where it occurs both ways (an equivalence, a `DisjointUnion`), it folds only when its whole member becomes `⊤` or `⊥` (`A ≡ ≤2 d`, `g06`), and then the folded axiom is added and the original kept. A definition's twin doubled the definition on `ore_ont_10109` (+40% CPU, nothing gained), so otherwise the count stays.
- **Not folded, signalled misses** (the same as with the fold off): a `≤k` inside a larger equivalence member, `A ≡ B ⊓ ≤2 d` under a boolean range (`HermiT`: `B ⊑ A`; review probe `s/p_equiv_and`), or `DisjointUnion(A, ≤2 d, B ⊓ ≤2 d)` (`B` unsat; `s/p_du_mixed`); ranges the fold does not count (mixed-type unions, integers beyond `i64`, `xsd:token`). Neither engine reads these counts against the range, and `completeness_guaranteed` stays `false`.
- **Provenance.** `prove` cites the original axiom with its range and property-inclusion premises (`InternalOntology::capacity_folds`).

- **Kill switches.** `RUSTDL_DKEY_CAPACITY_FOLD=0` for the fold; `RUSTDL_DISJOINT_VALUE_CROSS_BUCKET=0` for the cross-bucket shared-value compare.

A count that the range neither forbids nor forces is not folded and still goes through classify's counting routes; the general wedge number-restriction gap with object roles (`DisjointClasses(C, ≤2 r)` with `⊤ ⊑ ≤2 r`) is #600's and is reported through `trusted_sat_refutations`.

Literals that conversion drops (`xsd:token`, `rdf:PlainLiteral` mixed into a range) are reported in `dropped` (`a_plain`, `b_str_tok`, `a_intdec`).

## Unqualified `≥1`

An unqualified `≥1 d` / `∃d.rdfs:Literal` is counted only on a member of a disjoint data pair. Elsewhere it can clash only against an empty filter, which is an empty key that #589 signals. This keeps the main-tableau gates off the many ordinary `≥1 d` restrictions; on the ORE pool the change reaches 2 files.
