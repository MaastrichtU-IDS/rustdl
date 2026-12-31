# Grouping individuals for the consistency check

**Date:** 2026-12-31 · **Status:** design with proof, for review. Nothing is built.
**Evidence:** `~/rustdl/tmp/kmprof/REPORT.md` (proposal 2), prototype `quot.rs` in `proto.patch`,
scratch in `~/rustdl/tmp/unread`.

## Statement

Many files have thousands of individuals with few different descriptions. Put the individuals into
groups, write one name for each group, and check the smaller ontology `G`.

> **Theorem 1.** If `G` is consistent, so is `O`.

This holds for **every** grouping and all of OWL 2 DL with rules, keys, nominals and data, provided
the renaming is done completely (R1 to R3). Equal types and matching edges are *not* needed. They
only make it likelier that `G` is consistent when `O` is.

## Construction

`g` maps every individual to the representative of its group. `G` is `O` with every individual `a`
replaced by `g(a)`, under three rules:

- **(R1) Everywhere.** Assertions, negative assertions, `SameIndividual`, `DifferentIndividuals`,
  `ObjectOneOf`, `ObjectHasValue`, rule atoms, also inside class expressions. If an individual stands
  in a place the code does not rename, do not group.
- **(R2) Inequalities survive.** No two members of one `DifferentIndividuals` are in one group.
  Otherwise `G` counts as inconsistent (fall back).
- **(R3) Names stay names.** A group with a named individual has a named representative. Needed only
  with keys or rules.

## Proof

`G` says the same as `O⁺ = O ∪ {SameIndividual(a g(a)) : a}`, and `O ⊆ O⁺`. In detail: let `J` be a
model of `G`. Let `I` be `J` with `a^I := g(a)^J` for every individual `a` of `O`; domain, classes,
roles and data stay. An axiom `α` of `O` became `g(α)`, and `α` under `I` means exactly what `g(α)`
means under `J`, because the two differ only in names that denote the same element. So `I ⊨ α`. For
keys and DL-safe rules the set of *named* elements must be the same: every named element of `I` is
some `a^I = g(a)^J` with `a` named, and `g(a)` is named by R3. The other direction holds because
`g(a)` is itself a name in `O`. ∎

No unfolding of the model is needed. **OWL has no unique names**, so a model of `O` may give two
individuals one element, and that is all grouping does.

**Can grouping hide a clash?** No. A clash in `O` is a proof from `O`, hence from `O⁺`, hence from
`G`. The worry about counts turns round: if `c` has two `r`-successors and `r` is functional, `O`
already forces them to be equal, and only an inequality makes a clash. Every inequality in OWL is
either stated (R2) or follows from axioms that `G` keeps.

## Construct by construct

"Effect" is what grouping can do to a consistent `O`; it costs a fallback, never an answer.

| construct | safe? | effect |
|---|---|---|
| `SameIndividual` | yes | none; members of one group vanish from the axiom |
| `DifferentIndividuals` | **only with R2** | two members in one group: fall back |
| no unique names | the reason it works | |
| nominals, `HasValue` in the TBox | **only with R1** | `{a}` and `{b}` become one class; more follows from `G` |
| negative assertions | yes | `¬r(a b)`, `r(c d)` with `a~c`, `b~d`: clash |
| functional, `≤n`, `≥n`, `=n` | yes | successors with contradicting types meet: clash |
| irreflexive, asymmetric, disjoint roles | yes | `r(a b)` with `a~b` becomes a loop: clash |
| `∃r.Self` on the left | yes | a loop appears and its consequences with it |
| keys, DL-safe rules | **only with R3** | more premises match |
| data assertions, ranges | yes | two values on a functional data property: clash |
| universal role, inverses, chains | yes | more edges meet |

### Cases that fail when a rule is broken (each confirmed with HermiT)

1. **R1.** `r(a b)`, `C(a)`, `C(b)`, `C ⊑ ∀r.¬{b}`. Inconsistent. With `b` renamed to `a` in the
   assertions but not in the class axiom: `r(a a)`, `C(a)`, `C ⊑ ∀r.¬{b}`: consistent. rustdl gives
   the same two answers.
2. **R2.** `a ≠ b`, `r(c a)`, `r(c b)`, `r` functional. Inconsistent. Grouped it holds
   `DifferentIndividuals(a a)`. OWL reads the operands as a set, HermiT and rustdl
   (`set_operands.rs`, #538) both drop the repetition, and the answer is "consistent". **So plain
   renaming followed by today's conversion is unsound.** This is the most dangerous case, because the
   theorem alone does not show it.
3. **R3.** `HasKey(C () (d))`, `C(a)`, `C(b)`, `d(a 1)`, `d(b 1)`, `E(a)`, `F(b)`, `E`, `F` disjoint.
   Inconsistent. With `a` written as an anonymous `_:x`: consistent, since keys skip anonymous
   individuals. In the prototype the smallest name represents a group, and horned-owl sorts anonymous
   ones first. It is safe only because it refuses keys and rules.

## What the grouped answer may be used for

**Only for "O is consistent".**

- "`G` is inconsistent" says nothing about `O`: `r(a b)`, `r` irreflexive, `a~b`.
- **Class subsumptions of `G` are not those of `O`** when nominals occur. `A ⊑ {a}`, `{b} ⊑ B`,
  `C(a)`, `C(b)`: `G ⊨ A ⊑ B`, `O` does not. That would be a false positive.

> **Theorem 2.** Let the TBox `T` have no nominal and no universal role, and let `O` be consistent.
> Then `O` and `T` have the same subsumptions between class names and the same empty classes.

Proof: the disjoint union of a model of `O` and a counterexample from a model of `T` is a model of
`O`. Rules and keys speak of named elements, which are all in the first part. ∎ This is today's
Lever A (`classify_tbox_only_enabled`, `reasoner/src/lib.rs:9501`), with the same condition.

**The prototype classifies `G` and this should not be shipped as it is.** Its condition (no nominal)
makes the hierarchy of `G` right *if `G` really is consistent*. But "consistent" often rests on a
trusted wedge `Sat`. If that is wrong about `G` while `O` is consistent, everything follows from `G`,
and a stage that finds part of it would report a false subsumption or empty class. With `T` or `O`
this can not happen: both are subsets of `O`. So use `G` for one bit and classify `O` or `T`.

## Does a later stage use the check's model or its facts about individuals?

Yes, in three places, and none may see `G`:

- `wedge_cache` goes from the pre-check into `derive_nominal_same` (`classify.rs:5781`), which asks
  it which individuals must be equal and **adds** these equalities to the ontology. A cache built from
  `G` would call all members of a group equal: false positives with nominals. Hand over `None`; the
  function then builds its own from `O` when it has a candidate.
- `capture` gives the wedge's model to `realize` as a witness (#430). It must stay a model of `O` with
  a type set for each individual. With a capture requested, do not group.
- `rules_last` returns such a witness too.

`prepared.abox_verdict()`, the late consistency probe and `fast_path_data_count_verify` work on `O`.
They stay as they are and can still find a clash.

## Admission

For safety: R1 to R3. For value: at least 1,000 assertions and at most half as many groups as
individuals. For the likelihood of success, the group key is

- the set of asserted class expressions;
- the values of data properties that are functional or counted (`≤n`, `=n`), also through
  super-properties;
- a mark of its own for every individual in a `DifferentIndividuals` or a negative assertion.

First version: also refuse keys, rules and nominals in the TBox. Not for the theorem, but because
R1 and R3 then have less to go wrong, and Theorem 2 needs the last one.

## What was tested

*Random files against HermiT* (`fuzzb.py`, `genb.py`): 1,500 files with 6 named and 2 anonymous
individuals, all constructs of the table except the universal role and disjoint unions, grouped **at
random** (30 % by asserted types).

| variant | hidden inconsistencies |
|---|---|
| R1 to R3 kept | **0** of 325 inconsistent files |
| R1 broken (only assertions renamed) | 27 |
| R2 broken (repeated operands collapse) | 6 |
| R3 broken (anonymous representative) | 0 of the 702 that HermiT accepts; shown only by the written case 3 |

Both consistent: the class hierarchy is the same on all 490 files without nominals, and *different on 59
of 216 with nominals*, which confirms that `G` must not be classified there.

*Reach, all 1,920 pool files*: 1,146 have assertions, 654 at least 1,000. Of these 594 shrink to half or
less, **352** also have no nominal, universal role, key or rule. 26 of them are unfinished in the study's
timing table. The median file with 1,000 assertions has 22 individuals per group.

*rustdl*, both flags on, 70 random files (at least 300 assertions, under 25 CPU-s), one run each, whole
processes: `consistent` on `G` says consistent on 63, inconsistent on 4 (`O` is reported consistent on
all 4, for two of them as undetermined) and unknown on 3. The hierarchy of `T` equals that of `O` on all
70. CPU-s: `O` 256; `G` 149, or 209 with the fallback runs; `T` 47.

**What the safe version saves is not measured.** `G` for the check and then a separate process for `T`
costs 209 + 47 = 256, so nothing is gained if every step is done twice. Inside one run, parsing and most
of the conversion are shared, and the gain should come near to that of the prototype (209). The first
step has to show this.

## Where in the code

- New module `abox_group.rs`: `group(&InternalOntology) -> Option<InternalOntology>`, on the converted
  axioms. `Axiom` and `ConceptExpr::Nominal` list every place with an individual, so R1 is a match
  without a wildcard arm. The conversion collapses repeated operands *before* this point, so R2 must be
  checked here, on the pairs. **Not covered by R1 as written:** fresh classes that conversion makes for
  individuals or literals, `rule_check` and `beside`. Refuse if the last two are set.
- `classify_inconsistency_precheck_capturing` (`lib.rs:4339`), after the first test of `closure`: if
  `capture` is `None` and `group` admits, run routes 1 and 2 on `G` with a local cache.
  - *Consistent* from a route that says so today: return `false`, `wedge_cache` stays `None`.
    `mark_consistency_trusted_wedge` and `note_consistency_trusted_gaps` as today.
  - *Inconsistent, stalled, cut, rejected block (#661)*: go on with `O` as today, with **all**
    thread-local signals of the attempt cleared.
- `closure` is the saturation of `O`. The arms for a stalled or rejected wedge hand it to the main
  tableau as `bounded_prep`; for `G` it would be the wrong one. Since both are fallbacks here, the main
  tableau never runs on `G`.
- The data check (#918, `wedge_sat_needs_data_check`) must be asked about `O`, not `G`:
  what the check answers about `O` later must not depend on how values were pooled.
- Signal: `ClassificationStats::abox_groups: Option<(individuals, groups, outcome)>`. Trust in the
  wedge is reported by `relies_on_trusted_consistency` as today, nothing new is needed.
- `rustdl consistent`: the same helper may be used for the answer "consistent"; second step.
- `realize`: no grouping. It asks about individuals.

## Tests to write

- The three cases above, one per rule, through `classify`, `consistent` and `realize`.
- One consistent file per row of the table on which `G` is inconsistent: the answer is "consistent",
  and the signal says "fell back".
- `A ⊑ {a}`, `{b} ⊑ B`: no `A ⊑ B`; and a `derive_nominal_same` case with two grouped individuals.
- Sabotage: drop R1 for one axiom kind at a time, drop R2, prefer anonymous representatives. Each
  must fail a named test and the random test.
- Random files with random groupings against HermiT (`fuzzb.py`), and the pool in two arms.

## Smallest first step

Only the pre-check inside `classify`, behind `RUSTDL_ABOX_GROUPING=1`, default OFF: no nominals, keys
or rules, R2 by the marks in the key, `O` classified afterwards as today. Measure what that saves
before anything else: the prototype's 229 CPU-s include the gain from classifying `G`, and this step
gives only the part of the pre-check. If the rest matters, the second step is to classify `T` after
the check (Theorem 2), not `G`.
