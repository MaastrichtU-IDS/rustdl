# Grouping individuals for the consistency check

**Date:** 2026-12-31 · **Status:** design with proof, corrected after an independent
review. **Measured on 2027-01-01, not built** (see the next section).
**Evidence:** `~/rustdl/tmp/kmprof/REPORT.md` (proposal 2), prototype `quot.rs` in `proto.patch`,
scratch in `~/rustdl/tmp/unread`.

## Result: measured on 2027-01-01, not built

A prototype of the smallest first step (the last section), on the ORE pool with one thread and one run for each arm.

- **Bound.** In the 60 s sweep of 1,920 files the consistency check takes 1,190 of 5,312 CPU-s (22%). On the
  eligible files with at most half as many groups as individuals it takes 591, that is 11%.
- **Prototype**, 359 such files, limit 90 s. The grouped wedge says "consistent" on 290 and fails on 63: 34 models
  rejected for a block (#661), 18 stalled, 11 inconsistent. The other 6 gave no result for the attempt.
- **It loses time.** The 347 files that finish in both arms take 1,725 instead of 1,646 CPU-s, all with the same
  content: the successes save 161, the failures cost 240.
- **Two answers are lost.** `ore_ont_1579` and `5295` go from 10 CPU-s to no answer in 90 s.
- **The grouped wedge overran its limit of 12 s**, in these two and, with 20 to 24 s, in four others. Seen only on
  grouped ontologies; the cause was not traced.
- **With a limit on the attempt** (*calculated from the single runs, not run*): 2 s would save about 157 CPU-s (3.0%),
  1 s about 115 (2.2%), and 227 (4.3%) if failures cost nothing. This assumes that the wedge keeps to its limit.
- **No unanswered file is rescued within 60 s.** Where the check of these files was reached it takes 1 to 10 s, and the
  rest of the run is too long. `11745` finished in 79 CPU-s with grouping and not in 90 s without.

Why it gains little: most of the checks that cost the most are ones where the grouped wedge fails too (`15680`, `1182`, `6923`,
`11207`, `10697`), so the attempt comes on top. Where it succeeds the check was mostly cheap already.

## Statement

Many files have thousands of individuals with few different descriptions. Put the individuals into
groups, write one name for each group, and check the smaller ontology `G`.

> **Theorem 1.** If `G` is consistent, so is `O`.

This holds for **every** grouping and all of OWL 2 DL with keys, nominals and data, provided the
renaming is complete and no axiom loses an operand by it (R1 to R4). Equal types and matching edges are
*not* needed. They only make it likelier that `G` is consistent when `O` is.

## Construction

`g` maps every individual to the representative of its group. `G` is `O` with every individual `a`
replaced by `g(a)`, under four rules:

- **(R1) Everywhere.** Assertions, negative assertions, `SameIndividual`, `DifferentIndividuals`,
  `ObjectOneOf`, `ObjectHasValue`, rule atoms, also inside class expressions. If an individual stands
  in a place the code does not rename, do not group.
- **(R2) Inequalities survive.** No two members of one `DifferentIndividuals` are in one group.
  Otherwise `G` counts as inconsistent (fall back).
- **(R3) Names stay names.** A group with a named individual has a named representative. Needed only
  with keys or rules.
- **(R4) Lists keep their length.** If renaming makes two operands of one `DisjointClasses` or
  `DisjointUnion` equal that were different, fall back. The axiom says something about each *pair* of
  operands, and OWL reads them as a set: `{a}`, `{b}` with `a~b` become one operand, and the pair
  "`{a}` and `{b}` are disjoint" is gone. (`DisjointClasses({a} {a} C)` in `O` itself is one operand
  already and says nothing.) Compare after conversion of the operands, since `{a b}` and `{b}` can
  meet too. In the other lists of expressions (`EquivalentClasses`, `⊓`, `⊔`) a repetition is harmless.

The first version admits no individual in a class axiom, so R4 can not be violated there.

## Proof

`G` says the same as `O⁺ = O ∪ {SameIndividual(a g(a)) : a}`, and `O ⊆ O⁺`. In detail: let `J` be a
model of `G`. Let `I` be `J` with `a^I := g(a)^J` for every individual `a` of `O`; domain, classes,
roles and data stay. Read `g(α)` as the axiom with its operands as a *list*; by R2 and R4 the set that
OWL makes of it says the same. An axiom `α` of `O` became `g(α)`, and `α` under `I` means exactly what `g(α)`
means under `J`, because the two differ only in names that denote the same element. So `I ⊨ α`. For
keys the set of *named* elements must be the same: every named element of `I` is
some `a^I = g(a)^J` with `a` named, and `g(a)` is named by R3. Rules are excluded: their meaning on
anonymous individuals and expressions has to be fixed first. The other direction holds because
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
| `DisjointClasses`, `DisjointUnion` | **only with R4** | two operands become one: fall back |
| nominals, `HasValue` in the TBox | **only with R1** | `{a}` and `{b}` become one class; more follows from `G` |
| negative assertions | yes | `¬r(a b)`, `r(c d)` with `a~c`, `b~d`: clash |
| functional, `≤n`, `≥n`, `=n` | yes | successors with contradicting types meet: clash |
| irreflexive, asymmetric, disjoint roles | yes | `r(a b)` with `a~b` becomes a loop: clash |
| `∃r.Self` on the left | yes | a loop appears and its consequences with it |
| keys | **only with R3** | more premises match |
| rules | not claimed | refuse |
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
4. **R4.** `DisjointClasses({a} {b} C)`, `{a}(b)`. Inconsistent. Grouped: `DisjointClasses({a} C)`,
   `{a}(a)`: consistent.

## What the grouped answer may be used for

**Only for "O is consistent".**

- "`G` is inconsistent" says nothing about `O`: `r(a b)`, `r` irreflexive, `a~b`.
- **Class subsumptions of `G` are not those of `O`** when nominals occur. `A ⊑ {a}`, `{b} ⊑ B`,
  `C(a)`, `C(b)`: `G ⊨ A ⊑ B`, `O` does not. That would be a false positive.

> **Theorem 2.** Let the TBox `T` have no nominal, let the universal role occur **nowhere in `O`**, not
> in an assertion either, and let `O` be consistent. Then `O` and `T` have the same subsumptions between
> class names and the same empty classes.

Proof: the disjoint union of a model of `O` and a counterexample from a model of `T` is a model of
`O`. An assertion speaks of the first part only, unless it holds the universal role; keys speak of named
elements, all in the first part. ∎ **Failing case:** `a : ∀U.B` entails `A ⊑ B` for every `A` (HermiT
confirms it), and `T` is empty. Today's Lever A (`classify_tbox_only_enabled`,
`reasoner/src/lib.rs:9501`) checks nominals, also in assertions, but
not the universal role: rustdl misses `A ⊑ B` here, with `universal_role_ordinary: true` as the signal.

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
  a type set for each individual. **`capture == None` does not mean "not `realize`"**: `realize` passes
  `None` when its witness flags are off (`realize.rs:2423`), and the n² classifier, sessions and
  `diagnose` reach the same function.
- `rules_last` returns such a witness too.

`prepared.abox_verdict()`, the late consistency probe and `fast_path_data_count_verify` work on `O`.
They stay as they are and can still find a clash.

## Admission

For safety: R1 to R4, decided **on the source** (`SetOntology`), not on the converted axioms. For
value: at least 1,000 assertions and at most half as many groups as individuals. For the likelihood of
success, the group key is

- the set of asserted class expressions;
- the values of data properties that are functional or counted (`≤n`, `=n`), also through
  super-properties;
- a mark of its own for every individual in a `DifferentIndividuals` or a negative assertion.

First version: also refuse keys, rules, the universal role and individuals in class axioms. This must
be read off the source: conversion turns some keys into `SameIndividual`, records the others only in
`dropped`, and turns data assertions into class assertions, so on the converted form a refusal can come
too late.

## What was tested

*Random files against HermiT* (`fuzzb.py`, `genb.py`): 1,500 files with 6 named and 2 anonymous
individuals, all constructs of the table except the universal role and disjoint unions, and without
individuals inside `DisjointClasses` (so it could not find R4), grouped **at
random** (30 % by asserted types).

| variant | hidden inconsistencies |
|---|---|
| all rules kept | **0** of 325 inconsistent files |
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

- New module `abox_group.rs`: `eligible(&SetOntology) -> Option<Groups>` before conversion, and
  `group(&InternalOntology, &Groups) -> InternalOntology` on the converted axioms. `Axiom` and
  `ConceptExpr::Nominal` list every place with an individual, so R1 is a match without a wildcard arm.
  Refuse if `rule_check` or `beside` is set.
- **An explicit parameter** `Option<&Groups>` of `classify_inconsistency_precheck_capturing`
  (`lib.rs:4339`), `Some` only from `classify_with_budget`. Every other caller passes `None`. If it is
  `Some`, and after the check of `O` itself for a clause that fails on every element (it stays as it
  is), run **the wedge** on `G` with a cache of its own.
  - *`Sat` from the wedge*, not cut, block not rejected (#661): "consistent", `wedge_cache` stays `None`,
    `mark_consistency_trusted_wedge` and `note_consistency_trusted_gaps` as today. **Nothing else counts:**
    the saturation with assertions (route 1) finds clashes; that it finds none certifies nothing.
  - *Everything else:* go on with `O` as today. Restore the thread-local signals to their values before
    the attempt, as `with_classify_stats` does: undetermined, trusted, wedge report (with its refire
    cut) and gaps; and count the string checks of the attempt separately (`with_string_check_scope`).
- `fast_path_data_count_verify`, `probe_says_inconsistent` and `prepared.abox_verdict()` keep `O`.
- `closure` is the saturation of `O`; the main tableau never runs on `G`.
- The data check (#918, `wedge_sat_needs_data_check`) must be asked about `O`, not `G`:
  what the check answers about `O` later must not depend on how values were pooled.
- Signal: `ClassificationStats::abox_groups: Option<(individuals, groups, outcome)>`. Trust in the
  wedge is reported by `relies_on_trusted_consistency` as today, nothing new is needed.
- `rustdl consistent`: the same helper may be used for the answer "consistent"; second step.
- `realize`: no grouping. It asks about individuals.

## Tests to write

- The four cases above, one per rule, through `classify`, `consistent` and `realize`.
- One consistent file per row of the table on which `G` is inconsistent: the answer is "consistent",
  and the signal says "fell back".
- `A ⊑ {a}`, `{b} ⊑ B`: no `A ⊑ B`; and a `derive_nominal_same` case with two grouped individuals.
- `a : ∀U.B`: no reduction to `T`. `realize` with its witness flags off: not grouped.
- A fallback after a cut attempt on `G`: every signal is the same as without grouping.
- A key that conversion turns into `SameIndividual`, and one that it drops: refused.
- Sabotage: drop R1 for one axiom kind at a time, drop R2, prefer anonymous representatives. Each
  must fail a named test and the random test.
- Random files with random groupings against HermiT (`fuzzb.py`), and the pool in two arms.

## Smallest first step

Only the pre-check inside `classify`, behind `RUSTDL_ABOX_GROUPING=1`, default OFF: no nominals, keys
or rules, R2 by the marks in the key, `O` classified afterwards as today. Measure what that saves
before anything else: the prototype's 229 CPU-s include the gain from classifying `G`, and this step
gives only the part of the pre-check. If the rest matters, the second step is to classify `T` after
the check (Theorem 2), not `G`.
