# Unread existentials: leaving out `C ⊑ ∃r.B` when nothing can use it

**Date:** 2026-12-31 · **Status:** design with proof, for review. Nothing is built.
**Evidence:** `~/rustdl/tmp/kmprof/REPORT.md` (proposal 1), scratch in `~/rustdl/tmp/unread`.

## Statement

`O` is the ontology `classify` reads. `D ⊆ O` is a set of axioms `A ⊑ ∃r.F`. The idea is to
classify `O` without `D`.

**No wrong positive is possible, whatever the condition.** `O` without `D` is a subset of `O`, so
whatever follows from it follows from `O`: subsumption, empty class, inconsistency. A mistake in
this note costs *misses*. They would be silent (`incomplete: false`, the D10 shape), so the
conditions still need a proof.

## Conditions

Let `K = O \ D` be what is kept.

**(C1) Read roles.** An occurrence of a role *reads* it if the axiom can break when the role gets
more edges. Polarity: the right side of `⊑`, the class of an assertion, a domain or a range is
positive; the left side and every member of `DisjointClasses` is negative; every member of
`EquivalentClasses` and `DisjointUnion` is both. `¬` and the filler of `≤n` swap the polarity.

| place in `K` | reads `r`? |
|---|---|
| `∃r.X`, `≥n r.X`, `∃r.Self`, `HasValue(r a)`, positive | no: more edges keep it true |
| the same, negative (left-side existentials, `¬∃r.X`, definitions) | **yes** |
| `∀r.X`, `≤n r.X`, positive | **yes** |
| `∀r.X`, `≤n r.X`, negative | no |
| `=n r.X`, any polarity | **yes** |
| functional, inverse-functional, irreflexive, asymmetric, disjoint roles | **yes** |
| domain, range (class other than ⊤) | **yes** (relaxed under "Domain and range") |
| negative role assertion; role in `HasKey` | **yes** |
| `owl:bottomObjectProperty` | always read, so `r ⊑ bottom` makes `r` read |
| transitive, symmetric, reflexive, role assertion | no |
| data properties | not concerned: only object existentials are left out |

Then close downwards. If `s` is read, so is `r` for: `r ⊑ s`; `r` in a chain with head `s`;
`r`, `s` equivalent or declared inverse. `r⁻` counts as `r`. A role that is not read is *unread*,
and every role above an unread role is unread.

**(C2) Shape of `D`.** `A` is a class name. The right side is `∃r.F` or `≥n r.F` (`n ≥ 1`) or
`HasValue(r a)`, and `F` is `⊤`, a class name, `{a, …}` (only under `∃` or `≥1`), again such an existential, or an
intersection of these with *at most one* class name. Every role in it is unread.
`B₁ ⊓ B₂` is not admitted: no class name says whether it can have a member.

**(C3) What `K` may not contain.** No nominal (`ObjectOneOf`, `ObjectHasValue`) in a class axiom,
domain or range; in a `ClassAssertion` it is harmless. No use of `owl:topObjectProperty` except as
a super-role. No SWRL rule (a proof for DL-safe rules looks possible; not done).

**(C4) Fillers.** `need(D)` is the set of pairs `(A, B)` with `B` a class name in the filler of a
dropped axiom of `A`. If `B` is empty in every model of `K`, `A` must be too.

> **Weakest rule.** Classify `K`. Let `U` be the `A` with `(A, B) ∈ need(D)`, `B` found
> unsatisfiable (or `owl:Nothing`), `A` not. If `U = ∅`, stop. Otherwise add `A ⊑ ⊥` for `A ∈ U`
> and repeat, or, more simply, classify `O` in full.

So an unsatisfiable class alone is no reason to go back, as the study had proposed. Only an
unsatisfiable *filler* is, and only if its `A` is not empty anyway.

## Theorem

Let `K* = K ∪ {A ⊑ ⊥ : A ∈ U}` be the result of the repetition. Under C1 to C4, `O` and `K*` have
the same subsumptions between class names, the same unsatisfiable classes, and the same consistency.

**`K*` ⟹ `O`.** By induction over the rounds: if `O ⊨ K` with the additions so far, and that
entails `B ⊑ ⊥`, then `O ⊨ A ⊑ ∃….B ⊑ ⊥`.

**`O` ⟹ `K*`.** If `K*` is inconsistent, so is `O`, and both entail everything. Otherwise let `I`
be a model of `K*` (for a non-subsumption, with some `x ∈ C \ E`). Build a model of `O` that has
the same `x`.

1. *Witnesses.* For every `(A, B) ∈ need(D)` with `A ∉ U` and `A` satisfiable, `B` is satisfiable
   with respect to `K*`. Take a model `J_B` of `K*` with a member of `B`, as many disjoint copies as
   the largest `n` in `D`. Let `M` be the disjoint union of `I` and all copies. Individuals are read
   in `I`. By C3 every class axiom, role axiom and key speaks about one element and what is connected
   to it (a key only about named elements, all in `I`), so `M` is a model of `K*`.
2. *New edges.* Let `M'` be `M` with every unread role interpreted as **all pairs** of elements.
3. *`K*` still holds.* Read roles are unchanged. In a class expression, unread roles occur only
   where more edges make a positive expression larger and a negative one smaller, so each `⊑` stays
   true. A role axiom with an unread head has "all pairs" as its head. One with a read head has only
   read roles in its body, so nothing in it changed. Symmetry, transitivity, reflexivity, inverse
   and equivalence hold of "all pairs". The axioms that forbid edges are only about read roles.
4. *`D` holds.* Take `A ⊑ ∃r.F` and `y ∈ A`. If `A` is unsatisfiable in `K*`, there is no `y`.
   Otherwise there are `n` members of `F`, by induction on `F`: `⊤` has the elements of the copies
   (add a copy of `I` without its individuals if there are too few), a name `B` has the members in
   its copies, `{a}` has `a`, an existential over an unread role holds at *every* element as soon as
   its filler has members, and an intersection with one name holds at that name's members. `y` is
   connected to all of them.
5. Class names have the same members as in `M`, so `x ∈ C \ E` still. ∎

**Circles need no special care.** Step 1 takes one witness per filler and step 2 connects them all
at once, so `A ⊑ ∃r.B`, `B ⊑ ∃s.A` is satisfied in one go, without well-founded order. If `A` is
empty for another reason, the emptiness runs round the circle one class per repetition.

**`≥2 r.{a}`** is empty, so a filler made of individuals is admitted for `∃` and `≥1` only.

## The stages of `classify`

Because the *input* is reduced, the theorem is about two ontologies and not about one engine. Every
stage then does what it always does, on `K*`:

- **Saturation.** Also true by itself, even where it is incomplete: from an edge over an unread role
  its rules give more edges over unread roles (inheritance, chains, super-roles) and, when the target
  is empty, `A ⊑ ⊥`. Triggers, domains, poisoned roles, functional merges and the inverse contexts
  all need a read role. `need(D)` replaces the one remaining rule.
- **Hypertableau.** `HyperCache::build` saturates its own copy and reads the edges as `exists_seed`
  (`reasoner/src/lib.rs:7806-7850`). It must therefore get `K*` as well. If only the first saturation
  skipped the facts, it would derive them again: no error, no gain.
- **Fragment gates.** `is_pure_el` and `saturator_complete_fragment` certify the saturation for the
  axioms they see. On `K*` they see `K*`, and the theorem carries the answer to `O`. **Unsafe:** a
  saturation that skips facts under a gate that looked at `O`, without the check of C4. That is D10.
- **Shared model.** `shared_model::Source` holds the *source* and checks the model against it, while
  the construction uses the reduced axioms. With `O` as source every model would fail on the dropped
  axioms and the searches it saves would come back. **`Source` must be built from `K*`.** Its claim
  becomes "does not follow from `K*`", which the theorem carries over.
- **Label heuristic, `trust_sat`, per-pair search.** They search in `K*`. The answers are as
  trustworthy as today.
- **Consistency check.** Role assertions over unread roles can go too, by the same proof.
- **`completeness_guaranteed`.** May be true for `O` when it is true for the run on `K*`, since then
  the emptiness of each filler is decided too. If the run on `K*` was cut, a filler may be empty
  unnoticed; `incomplete` is set then as today.
- **`dropped`, parse and conversion signals.** Must be computed from `O`, or an unsupported construct
  in a dropped axiom would vanish from the report. C2 admits nothing that conversion drops.

## Surfaces that keep all facts

| surface | why |
|---|---|
| `realize` | instances of `∃r.B` and role values; calls `classify_top_down_internal_capturing` itself, so a reduction in `classify_with_budget` does not reach it |
| `explain`, `prove`, justifications, repair | must cite the axioms |
| `verify-el`, `classify --saturation-only` | their subject is the closure of `O` |
| `sat-expr`, `subclass-expr`, `instances-expr`, property queries | **the query can read a role that `O` does not**: with `C ⊑ ∃r.B`, `∃r.B ⊑ ∃r.⊤` in a query needs the edge |
| `sat`, `subclass` | the theorem covers names, but one prepared ontology serves both kinds of query |
| `ClassifySession` (incremental) | a new axiom can start to read a role. Keep `O`; a change of the read set means a fresh run |

## Cases that fail (each confirmed with HermiT)

1. **Nominal in the TBox.** `C ⊑ ∃r.B`, `B ⊑ {a}`, `C ⊑ {a}`. `O ⊨ C ⊑ B`, because a member of `C`
   forces `a ∈ B`. Without the first axiom it is lost, although `r` is unread. No second copy of `B`
   can exist beside `a`, so step 1 fails.
2. **Universal role.** `C ⊑ ∃r.B`, `∃U.B ⊑ D`. `O ⊨ C ⊑ D`. (rustdl does not find it today.)
3. **Empty filler, seen too late.** `A ⊑ ∃r.B`, `B ⊑ ⊥`, `Y ⊑ A ⊔ Z`. `O ⊨ Y ⊑ Z`. Marking `A` and
   its subclasses empty in the finished result (`close_empty_classes`) misses it. So `A ⊑ ⊥` must
   go in as an axiom and the run be repeated.
4. **Empty circle.** `A ⊑ ∃r.B`, `B ⊑ ∃s.A`, `X ⊑ ∃r.B`, `A ⊑ E ⊓ F`, `E`, `F` disjoint. All of
   `A`, `B`, `X` are empty. One round finds `B`, the next `X`.
5. **Polarity.** `A ≡ G ⊓ ∃r.B` reads `r`: leaving out `C ⊑ ∃r.B` loses `C ⊑ A`.

## Domain and range (second step)

A domain or range need not block. Let `s` be a signed role reached from `r` by inclusions, inverses
and symmetry, not through a chain. For `Domain(s, X)` on the side of `A`, replace `A ⊑ ∃r.F` by
`A ⊑ X` (what `role_effects` does today). For `Range(s, X)`, `X` must be a told superclass of the
one name in `F`. No role above a chain that contains such a role may have a domain or range, and
roles nested in `F` may have none. Proof: as above, but instead of "all pairs" add only the edges
`(y, w)` for `y ∈ A` and its witness, and close them under the role axioms. Each new edge of `s`
starts in the domain and ends in the range, since a transitive step keeps the first start and the
last end. ∎

## How it relates to what exists

`role_effects` (`saturation/src/lib.rs:1130, 1727`) lists, per role, the super-roles with a domain or
a poisoned role. It only shortens what is *done* with a fact. The fact is still stored, copied to
every subclass and fed to the chains. `BareRoleDecls` (`classify.rs`, "observable") is the nearest
relative: the same closure without polarity, used to admit bare inverse and symmetry declarations.
It marks every role in any concept, so it can not be reused as it is.

## Where to put it

In `classify_with_budget` (`reasoner/src/classify.rs:2167`), on the `SetOntology`, before
`convert_ontology_with_deadline` and `Source::new`, as a pure function in a new module:
`unread::reduce(&SetOntology) -> Option<(SetOntology, Need)>`. Reasons: conversion, both saturations,
the wedge, the gates and `Source` all get the same axioms, and the other surfaces are not touched.
Dropped axioms may hold the only mention of a class, so add a `DeclareClass` for every name in them.
The CLI, Python and `diagnose` paths that call `classify` differently stay as they are.

Alternative inside the saturation: skip the push and keep an index `B ↦ {A}` for emptiness. It finds
empty fillers without a second run, but conversion, wedge and shared model gain nothing. Later, maybe.

## What was tested

*Random files against HermiT* (`fuzza.py`, `gen.py`; 3,000 files, 7 classes, 5 roles, features from
the whole table, individuals in half of them). 2,577 answered by HermiT, 479 refused by C3, 1,908
reduced, 6,805 axioms left out. After the repetition of C4: **no difference** in the 1,907 that could
be compared (273 needed a repetition), and none in 1,923 with the domain and range rule.
Every deliberately wrong condition was tried on the same files; all differences are misses:

| wrong on purpose | files | differ |  | wrong on purpose | files | differ |
|---|---|---|---|---|---|---|
| no filler check | 3,000 | 273 | | inverse ignored | 1,500 | 9 |
| left side not a reader | 1,500 | 18 | | functional ignored | 1,500 | 9 |
| super-roles ignored | 1,500 | 43 | | universal role admitted | 1,000 | 7 |
| chains ignored | 1,500 | 1 | | nominals admitted | 1,000 | 2 |
| `∀` ignored | 1,500 | 1 | | domain / range ignored | 1,000 | 15 / 3 |
| `≤n` ignored | 1,500 | 1 | | asymmetric, irreflexive ignored | 1,000 | 4 |
| definitions one-sided | 1,000 | 1 | | negative assertion ignored | 1,000 | 1 |
| `∃r.Self` on the left ignored | 1,500 | **0** | | disjoint roles ignored | 1,000 | **0** |

The two zeros: disjoint roles matter (`A ⊑ ∃r.B`, `r ⊑ s`, `r ⊑ t`, `s`, `t` disjoint: `A` is empty,
confirmed by hand with HermiT), so this row needs a written test. For `∃r.Self` I know no failing case
within OWL 2 DL and keep the row as a precaution. `HasKey` was in the random files, but not as a
sabotage. Rows with 1 or 2 hits are weakly tested.

*Reach, all 1,920 pool files* (`ore.tsv`): 1,392 have existentials. 768 are admitted with at least
one axiom left out, **441 with at least 300**, 50 of these unfinished in the study's timing table. 33.1
of 45.9 million existential axioms go. C3 refuses 444 files, but only 13 of them have 300 axioms to
lose. The domain and range rule adds 11 files. 78 files have at least 300 role assertions over
unread roles.

*rustdl on the full and the reduced file*, both flags on, 100 random admitted files under 8 CPU-s, one
run each: 99 same closure, 130 → 97 CPU-s with parsing. The other, `ore_ont_13690`, has an
unsatisfiable filler and loses one empty class: exactly C4, on a real file. On one file
(`ore_ont_1172`) `completeness_guaranteed` turns from false to true.

## Tests to write

- The five cases above and `cyclesat`, each compared with the full run; one test per row of the C1
  table in which the read changes a class subsumption, and one per "no" row in which `D` is not empty.
- Super-role, chain, declared inverse, `r⁻`, equivalent role: a reader one step above `r`.
- Shared model on: the number of certified classes is the same with and without the reduction.
- `dropped`, the class list, `realize`, `prove` and `subclass-expr` are the same with and without it.
- Sabotage: remove one row of the table at a time; the random test must fail for each.
- Two-arm sweep over the pool, closures compared, before the default changes.

## Smallest first step

`unread::reduce` with C1 to C4 without domain and range, behind `RUSTDL_UNREAD_ROLES=1`, default OFF.
Only if at least 300 axioms go. If `U ≠ ∅`, classify `O` in full. Report in `ClassificationStats` the
number of axioms left out and whether the full run was needed.
