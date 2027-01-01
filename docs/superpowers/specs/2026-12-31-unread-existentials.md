# Unread existentials: leaving out `A ⊑ ∃r.F` when nothing can use it

**Date:** 2026-12-31 · **Status:** the first step is built (`crates/owl-dl-reasoner/src/unread.rs`,
`RUSTDL_UNREAD_ROLES=1`, default OFF); see "What was built". The proof was corrected after two
independent reviews, and the use of undecided fillers after a third (C4). **Evidence:** `~/rustdl/tmp/kmprof/REPORT.md` (proposal 1), scratch in
`~/rustdl/tmp/unread`. "Changed after the review" at the end lists what the first version had wrong.

## Statement

`O` is the ontology `classify` reads. `D ⊆ O` is a set of axioms `A ⊑ ∃r.F`, and `K = O \ D`. The
idea is to classify `K` in place of `O`.

**No wrong positive is possible, whatever the conditions.** `K ⊆ O`, so every subsumption, empty class
or inconsistency of `K` is one of `O`. A mistake in this note costs *misses*. They would be silent
(the D10 shape), so the conditions need a proof.

## Conditions

### C1. Which roles are read

*Polarity* of a class expression: `+` (the axiom survives if it gets more members), `−` (if it gets
fewer), `±` (only if unchanged). Every rule below says what happens to the role **and** to the filler.

| expression at polarity `p` | role | its parts get |
|---|---|---|
| class name, `⊤`, `⊥` | none | none |
| `¬X` | none | `X`: `p` reversed (`+`↔`−`, `±` stays) |
| `X ⊓ Y`, `X ⊔ Y` | none | each: `p` |
| `∃r.X`, `≥n r.X` | read unless `p` is `+` | `X`: `p` |
| `∀r.X` | read unless `p` is `−` | `X`: `p` |
| `≤n r.X` | read unless `p` is `−` | `X`: `p` reversed |
| `=n r.X` | **always** read | `X`: **`±`** |
| `∃r.Self` | read unless `p` is `+` | none |
| `HasValue(r a)` | read unless `p` is `+` | `a`: see C3 |
| `{a, …}` | none | see C3 |
| data restrictions | none | none |

| axiom of `K` | its class expressions | its roles |
|---|---|---|
| `C ⊑ D` | `C`: `−`, `D`: `+` | none |
| `EquivalentClasses`, `DisjointUnion` (also the defined class) | each: `±` | none |
| `DisjointClasses` | each: `−` | none |
| `ClassAssertion(C a)` | `C`: `+` | none |
| `Domain(r C)`, `Range(r C)` | `C`: `+` | `r` read, unless `C` is `⊤` |
| `DataPropertyDomain(d C)` | `C`: `+` | none |
| functional, inverse functional, irreflexive, asymmetric, `DisjointObjectProperties` | none | read |
| `NegativeObjectPropertyAssertion` | none | read |
| `owl:bottomObjectProperty`, wherever it stands | none | read |
| transitive, symmetric, reflexive, role assertion | none | not read |
| `r ⊑ s`; chain `r₁ … rₙ ⊑ s`; equivalent; declared inverse | none | see closure |
| other data axioms, `SameIndividual`, `DifferentIndividuals` | none | none |
| `HasKey`, rule | none | file refused (C3) |

`r⁻` counts as `r`. **Closure:** if `s` is read, so is `r` for `r ⊑ s`; *every* `rᵢ` of a chain with
head `s`; each role equivalent to `s` or a declared inverse of it. Repeat until nothing changes. A role
whose IRI is also used as a data property is read. A role that is not read is **unread**. `K` depends on
`D` and `D` on the unread roles, so scan **all** axioms of `O`: an axiom of the shape C2 reads nothing.

### C2. Which axioms may go

`SubClassOf(A E)`, `A` a class name (the proof covers `owl:Thing`; the code admits neither it nor
`owl:Nothing`), every role in `E` unread, and

- `E` is `∃r.F` or `HasValue(r a)`. No cardinality, not even `≥1`.
- `F` is one of: `⊤`; a class name; `{a, …}` with one or more **named** individuals **and nothing else
  beside it**; again an `E`; or an intersection, **after flattening**, of `E`s and *at most one* class
  name. `{a, …}` is **never** a member of an intersection, `B₁ ⊓ B₂` is not admitted.

The code should be a match without a wildcard: anything else stays in `K`.

### C3. When the whole file is refused

- `ObjectOneOf` or `ObjectHasValue` in a class axiom, or in the domain or range of an object or data
  property, **of `K`**. Harmless in a `ClassAssertion`.
- `owl:topObjectProperty` anywhere, except as the super-role of an inclusion.
- `owl:topDataProperty` anywhere: conversion joins all properties below it, object properties
  included, so a dropped `∃` could decide `data_case_split_risk`.
- a data cardinality with a data range other than `rdfs:Literal`, for the same flag ("Signals").
- any `HasKey`, any rule, any import that is not resolved.
- the nesting depth of `O` is over the limit of the conversion (`nesting_depth` on `O`, *before*).

### C4. Fillers

`need(D)` is the set of pairs `(A, B)` with `B` a class name in a filler of a dropped axiom of `A`.
The result for `K` is used only if `K` is found inconsistent (then `O` is too), or if for every pair
it is known that `B` has a member in a model of `K`, or that `A` has none. Otherwise `O` is classified
in full, and the result and all its signals are those of that run. There are two ways to know:

1. **The EL saturation decides every class of `K`** (`saturation_decides_classes`): without its
   assertions `K` is in the EL fragment, it has no nominal, no data value needs reasoning by cases
   (`data_case_split_risk`), and nothing was cut. Then a class that is not reported empty has a member.
2. **A checked model** (`RUSTDL_SHARED_MODEL`, on by default) **has a member of `B`**. The checker reads the axioms
   of `K`, assertions included, so this needs no other condition.

If neither can hold (`K` is not EL, and the shared model is off or its checker does not know a kind of
axiom in `K`, such as a data domain), `O` is classified without a run on `K`.

**Putting axioms back.** The saturation of `K`, and the models, can prove that a filler `B` is empty although
`A` is not known to be. Then only the axioms with such a pair are put back: `K' = K ∪ D'` with `D' ⊆ D`, and
`classify` starts again with `K'`. Nothing in the proof changes, since it is about any set of axioms to leave out
that C1 to C3 admit:

- *C1.* The axioms of `D` are never readers. An axiom put back has `∃` and `HasValue` at `+` only, nested
  ones in fillers included, and there neither reads its role (table C1). So `K'` reads the roles that `K`
  reads, and `D \ D'` still has only unread roles.
- *C2* is about each left-out axiom by itself.
- *C3.* All of it is asked of `O`, except that a left-out axiom may name an individual. Back in `K'` it would
  be a class axiom that does, and step 1 of the proof would fail. So such an axiom is not put back: `O` is
  classified.
- *C4* is asked again, of `K'`. Also whether `K'` is EL: an axiom that is back can make a symmetric or inverse
  role used, and the gate of the saturation then no longer admits it.

With `A ⊑ ∃r.B` back, `A` is empty, and so is what lies below `A`, which may be the filler of another axiom
of `D`. These go back in the same step. What follows through axioms of `K` is only seen in the next one. After
three such rounds `O` is classified at once, as it is when too few axioms are left for the two thresholds: what was
spent is spent, and from there on the same argument holds as at the start.

*Why 1 is enough, although consistency is often trusted.* With individuals, `classify` mostly trusts a
`Sat` of the wedge for the consistency (`relies_on_trusted_consistency`). If `K` is consistent, its
assertions decide nothing about classes: put a model of the other axioms beside a model of `K`; without
nominals no axiom can tell. So the closure, which is complete for the class axioms, is complete for `K`,
and the theorem below holds. If `K` is inconsistent after all, so is `O`, and the result says that
its consistency is trusted. This is the gap that the run on `O` has as well.

*Why not keep the result and count the other fillers.* The first version did
(`unread_fillers_undecided`). A missed empty `B` costs the inconsistency of `O` if an individual is in
`A`, or everything is. The consistency check of `O` reaches such a `B` and can prove it empty by a
search in the main tableau, or say that it did not finish; on `K` only a probe for `B` looks at
it, and trusts the wedge. So the result said `consistent: true` where the run on `O` says `false`
(`cases_split`, `cases_fun`; `php` with a short pair limit), and both consistency flags were false where
the run on `O` sets one (`php_top`). By the same route empty classes and subsumptions can be lost. Only
a run on `O` answers as well as a run on `O`.

## Theorem

If `K` is consistent and for every `(A, B) ∈ need(D)` either `B` is satisfiable in `K` or `A` is not,
then under C1 to C3 `O` and `K` have the same subsumptions between class names, the same empty classes,
and `O` is consistent.

`O` entails what `K` does. For the converse take a model `I` of `K`, for a non-subsumption with an
`x ∈ C \ E`, and build a model of `O` with the same `x`.

1. **Witnesses.** For each `(A, B) ∈ need(D)` with `A` satisfiable take a model `J_B` of `K` with a member
   of `B`. `M` is the disjoint union of `I` and all `J_B`; all share the one fixed data domain.
   Individuals are read in `I`. *`M` is a model of `K`:* a class expression without individual and without
   the universal role has in each part exactly the members it has there (induction; `≤n`, `=n` and `Self`
   included, as no edge leaves a part). So class axioms, domains and ranges hold. An assertion speaks
   about an element of `I`, whose neighbours are in `I`, so also the individuals inside its expression
   mean the same. Role axioms, chains and data axioms hold part by part. *Without C3 this step is false.*
2. **New edges.** `M'` is `M` with every unread role interpreted as **all pairs** of elements. Class
   names, read roles, data properties and individuals are as in `M`.
3. **Lemma.** An expression of `K` at `+` has in `M'` at least its members in `M`, at `−` at most, at
   `±` the same. By induction, one line per row of the table: `∃r.X`, `≥n` at `+`: more edges, more `X`.
   At `−`: `r` is read, so the same edges, and fewer `X`. `∀r.X` at `+`: same edges, more `X`; at `−`:
   more edges, fewer `X`. `≤n r.X` at `+`: same edges, and `X`, which stands at `−`, has fewer members;
   at `−`: more edges and more `X`. `=n` always: same edges, and `X` at `±` is the same. If only the
   role of `=n r.X` were kept, a change of `X` would change the count. `Self`, `HasValue`: at `+` more
   edges, at `−` the same. An expression at `±` has only read roles by these rows. So every class
   axiom, assertion, domain and range of `K` holds in `M'`.
4. **Role axioms of `K`.** With an unread head: the head is all pairs. With a read head: every role of the
   body is read by the closure, so nothing changed. This covers chains that mix read and unread roles:
   they exist only with an unread head. Equivalent and inverse roles are both read or both unread.
   Transitive, symmetric and reflexive hold of all pairs. The axioms that forbid edges, and `r ⊑ bottom`,
   concern read roles only.
5. **`D` holds.** Let `A ⊑ E` be in `D` and `y ∈ A`; so `A` is satisfiable. *Every filler `F` in `E` has a
   member in `M'`*, by induction: `⊤` has one; a name `B` has one in `J_B`; `{a, …}` alone has `a`; an
   `∃s.F'` or `HasValue(s a)` with `s` unread holds at **every** element as soon as `F'` has a member;
   an intersection of such expressions with one name holds at every member of that name. The last step
   fails for two names and for a name with `{a}`: each has a member, but perhaps no common one. `y` is
   connected to the member of `F`, as `r` is all pairs.
6. Class names are as in `M`, so `x ∈ C \ E` still. ∎

**Circles need no care.** Step 2 connects all witnesses at once: `A ⊑ ∃r.B`, `B ⊑ ∃s.A` needs no order.

## Signals

If the result for `K` is used, `K` and `O` have the same consequences between class names (if the
trusted consistency is right, see C4), so each signal of the run on `K` is true of `O`:

- **No positive is lost to a left-out axiom.** In case 1 the closure has all. In case 2 the engines
  work on `K`, where they can miss something as they can on `O`, under the same signals
  (`trusted_sat_refutations`, `incomplete`). Two runs of an incomplete engine with other search orders
  and time limits can still find different parts of the same consequences.
- **`consistent`.** In case 2 a model proves it, and `relies_on_trusted_consistency` is set to false
  (without the flag the shared model does not change that field), and with it the two counts of clauses that the
  trusted wedge refused or deferred. In case 1 see C4, and the next paragraph. An undetermined consistency of `K`
  leads to the run on `O`.
- **The check of a wedge model (#661).** The wedge's `Sat` for the consistency is trusted, unless its graph has a
  node that is blocked by one with more labels; then the main tableau decides within 2 s. An axiom that is left
  out can be what makes that node (`B ⊑ ∃r.B` is the simplest). So the run on `O` could prove what the run on `K` only trusts.
  Therefore in case 1 the main tableau is always asked about `K`, by the same code and with the same limit.
  What it proves of `K` holds for `O`; it can also find that `K` is inconsistent, and then `O` is.
- **`completeness_guaranteed`** is asked of the run on `K`. It may be true where the run on `O` says
  false, because what is left out was outside pure EL: correct, by the theorem.
- **Shared model:** "does not follow" means from `K`, which is the same.

**Diagnostics describe `O` by construction.** C2 and C3 are chosen so that a dropped axiom can never be
reported: it has only names, `∃`, `HasValue` and named individuals, all of which conversion takes; no
cardinality, so `nonsimple_out_of_profile` cannot count it; no data and no role shared with a data
property (but that is not enough for `data_case_split_risk`, see below); no universal role or role above it (`universal_role_ordinary`);
`collapsed_operands` never counts a `SubClassOf`. `HasKey` is refused because `convert/keys.rs::lower`
accepts a key only when the file has no class axiom, so leaving out the last one can erase the report.
So `dropped(K) = dropped(O)`, and nothing has to be converted twice. The notes of the RDF reader are
components of `K`. The first version of this paragraph overlooked one way: `A ⊑ ∃r.B` makes the
conversion see `B` as demanded of a filler, and then a count of `B` such as `≤2 d.xsd:integer` or
`≥2 d.xsd:integer` can set `data_case_split_risk`. Hence the refusal of such counts in C3. In debug builds and in the tests convert `O` too and compare all five fields.

**A second run** must start clean: drop the first result with its thread-local consistency signals
(`with_classify_stats` does it), keep the *original* deadline `t0 + global_budget`, and keep
`conversion_cut`: if the first conversion was cut, return its result, do not try again. With a global
budget the second run therefore has less time than today's only run and can be cut where that was not.

## Where in the code

`classify_with_budget` (`reasoner/src/classify.rs:2167`), before `convert_ontology_with_deadline` and
`Source::new`: `unread::reduce(&SetOntology) -> Option<(SetOntology, Need)>` in a new module. Add a
`DeclareClass` for each name in `D`. Every stage then works on `K`: both saturations (`HyperCache::build`
has its own, where enabled), the wedge, the fragment gates. `shared_model::Source` must be built from `K`,
or every model fails on `D`. **Unsafe:** a saturation that skips facts under a gate that looked at `O`.

This covers `rustdl classify` (`cli/src/main.rs:930`) and Python
(`py/src/classify.rs:403`). It does **not** cover the Rust functions `classify`, the timeout and global
variants and `classify_top_down*`: they stay on `O`, and the documentation has to say so.

These must keep all facts: `realize` (instances of `∃r.B`, role values); `explain`, `prove`,
justifications, repair (they cite axioms); `verify-el`, `--saturation-only`; every query with an
expression or a property, **because the query can read a role that `O` does not**; `sat`, `subclass`
(they share a prepared ontology with those); `ClassifySession` (a new axiom can start to read a role).

## Cases that fail when a condition is broken (each confirmed with HermiT, with and without `D`)

`D` is the first axiom. "Lost" is what `O` entails and `K` does not.

| # | ontology | lost |
|---|---|---|
| 1 | `C ⊑ ∃r.B`; `B ⊑ {a}`, `C ⊑ {a}` | `C ⊑ B`: nominal in the TBox |
| 2 | `C ⊑ ∃r.B`; `∃U.B ⊑ E` | `C ⊑ E`: universal role |
| 3 | `A ⊑ ∃r.B`; `B ⊑ ⊥`, `Y ⊑ A ⊔ Z` | `Y ⊑ Z`: marking `A` empty afterwards is too late |
| 4 | `A ⊑ ∃r.B`, `B ⊑ ∃s.A`, `X ⊑ ∃r.B` (all dropped); `A ⊑ E ⊓ F`, `E`, `F` disjoint | `B ⊑ ⊥`, `X ⊑ ⊥`: emptiness runs round a circle, one class per lookup, hence the full run |
| 5 | `C ⊑ ∃r.B`; `A ≡ G ⊓ ∃r.B`, `C ⊑ G` | `C ⊑ A`: polarity of a definition |
| 6 | `A ⊑ ∃r.(B ⊓ {a})`; `a : ¬B` | `A ⊑ ⊥`: individual inside an intersection |
| 7 | `A ⊑ ∃r.({a} ⊓ {b})`; `a ≠ b` | `A ⊑ ⊥`: the same without a name |
| 8 | `⊤ ⊑ ∃r.⊤`; `a : =0 s.(∃r.⊤)`, `s(a a)` | inconsistency: filler of `=n` |
| 9 | `⊤ ⊑ ∃r.⊤`; `HasKey(∃r.⊤ () (d))`, `d(a x)`, `d(b x)`, `a ≠ b` | inconsistency: class of a key |
| 10 | `A ⊑ HasValue(r a)`; `a : A`, `∃r.Self ⊑ ⊥` | inconsistency: `Self` on the left |
| 11 | `⊤ ⊑ ∃r.⊤`; `∀s.(∃r.⊤) ⊑ C` | `⊤ ⊑ C`: filler of a negative `∀` |
| 12 | `⊤ ⊑ ∃r.⊤`; `≤0 s.¬(∃r.⊤) ⊑ C` | `⊤ ⊑ C`: filler of a negative `≤` |
| 13 | `⊤ ⊑ ∃r.⊤`; `C ⊑ ≤0 s.(∃r.⊤)`, `C ⊑ ∃s.E` | `C ⊑ ⊥`: filler of a positive `≤` |

HermiT misses 9 as written, and finds it once the key's class has a name (`N ≡ ∃r.⊤`, `HasKey(N …)`). By
the semantics it is inconsistent; the random test therefore names such classes for
HermiT. Also confirmed: `r ⊑ s`, `r ⊑ t` with `s`, `t` disjoint, and a chain `r s ⊑ t` with `∃t.C` on the left.

## Second step: domain and range

A domain or range need not block. Let `s` be a signed role reached from `r` by inclusions, inverses and
symmetry, not through a chain. For `Domain(s X)` on the side of `A`, replace `A ⊑ ∃r.F` by `A ⊑ X`. For
`Range(s X)`, `X` must be a told superclass of the one name in `F`. No role above a chain that contains
such a role may have a domain or range, and roles nested in `F` may have none. Proof: instead of all
pairs add only the edges from `y ∈ A` to its witness and close them under the role axioms; each new edge
of `s` starts in the domain and ends in the range. Note that `A ⊑ X` is new, not a subset of `O`, so here
a mistake could give a *wrong positive*. It adds 11 pool files; leave it out until the first step is in.

## What was tested

*Random files against HermiT* (`fuzza.py`), first run on `K`, then with `A ⊑ ⊥` added until no filler
is empty. Four generators, 31,000 files, 9,684 reduced:

| generator | files | reduced | differ, corrected | differ, first version |
|---|---|---|---|---|
| `gen.py`, as before the review | 3,000 | 1,563 | **0** | 0 |
| `gen2.py`: only the constructs that were missing | 10,000 | 426 | **0** | 9 / 3 / 6 (`{a}` in `⊓` / filler of `=n` / key class) |
| `gen3.py`: the same, fewer refused files | 15,000 | 5,963 | **0** | 44 (42 / 1 / 1) |
| `mk5.py`: disjoint, `∀`, `≤`, chains over super-roles | 3,000 | 1,732 | **0** | not run |

3 of the reduced files could not be compared (HermiT gave up). HermiT also gave up on 4,570 of the
31,000 originals, and 9,727 are inconsistent.
*Why the first 3,000 files missed the three:* the generator never made `=n`, never put an individual
into an intersection, never denied a class of an individual, and used keys on class names only.

Rows broken on purpose, files that differ (all misses). `gen3`, 5,000 files: left side 61, no filler
check 61, super-roles 19, `Self` 6, irreflexive/asymmetric 5, definitions 1, inverse 1, chains 1.
`mk5`, 3,000 files: disjoint roles 430, `≤` 26, `∀` 19, chains 9. `gen`, before the review, 1,000 to
1,500 files: functional 9, universal role 7, nominal 2, domain 15, range 3, negative assertion 1. So every
row is caught by some generator; definitions, inverse and negative assertions only by single files.

The random files do not cover two extra restrictions, both on the safe side: roles shared with a data
property, and anonymous individuals in a filler.

*Reach, all 1,920 pool files.* **767 admitted** with at least one axiom left out, **441 with at least 300**;
33.1 of 45.9 million existential axioms go. Before the correction: 768 and 441. Refused: 444, for an
individual in a class axiom (436) or a rule (22), some for both; 12 of them have 300 axioms to lose. No pool file is
refused for a key or a universal property. Leaving out `≥n` costs no file: 13 axioms in the pool.

*rustdl on the full and the reduced file*, both flags on, 100 admitted files under 8 CPU-s, one run each:
99 same closure, 130 → 97 CPU-s. The other, `ore_ont_13690`, has an empty filler: C4 on a real file.

## Tests to write

- The 13 cases, each against the run on `O`; one test per row of both tables where a "read" changes an
  answer, and one per "none" where `D` is not empty.
- Fillers: nested and one-member intersections, `{a}` inside each, the same name twice, `owl:Nothing`,
  `A = owl:Thing`, an anonymous individual. Annotated axioms with nested annotations.
- Closure: a reader one step above `r` by super-role, chain (first, middle, last place), declared
  inverse, `r⁻`, equivalent role, `r ⊑ bottom`; `DisjointUnion`.
- Signals: a filler whose emptiness only a search finds leads to the run on `O`; the five diagnostics are equal with and without the reduction; a file with an assertion-only
  key and one `A ⊑ ∃r.F` still reports `HasKey`; a cut conversion does not lead to a second run.
- `realize`, `prove`, `subclass-expr` and the Rust functions listed above: unchanged.
- Sabotage: remove one row at a time; a named test must fail for each.
- Two-arm sweep over the pool, closures compared, before the default changes.

## What was built

`unread::reduce` with C1 to C4, without domain and range and without dropping role assertions, called
in `classify_with_budget` only, if at least 300 distinct axioms go. Where it differs from the text above:

- `owl:Nothing` in a filler: the axiom stays. It says by itself that `A` is empty.
- Class expressions nested more than 100 deep: refused.
- A filler with a name that rustdl reserves (`urn:rustdl-dkey:`, `urn:rustdl-rule:`): refused. Such a
  class is never in the list of empty classes.
- With the shared model, the run on `K` stops as soon as the models are made and one filler has no
  member in them. So the run on `O` comes after the saturation and the models, not after all searches.
- With a global time limit nothing is left out. After a filler is found empty, the full run would have
  less time than today's only run. Python's `classify` is therefore unaffected by the flag
  unless it is called with `global_timeout_ms=0`, because of its default limit of 60 s.
- An error in the run on `K` leads to the run on `O`.
- Two limits follow the size of an ontology: the contexts of `RUSTDL_SAT_INVERSE` (classes and existential
  facts) and those of the shared model (classes and individuals). `K` could reach one that `O` would
  not. So `InternalOntology::left_out` keeps how many `∃` and individuals are gone, and both add it.
  Both runs are inside the scope that turns the inverse contexts on.
- After a full run the counters that the process keeps (`saturation_inverse_cuts`,
  `wedge_block_validation`, ...) are set back in the command line program, so `classify --json` reports
  those of the full run. In a library they are cumulative and stay so.

- Less than one axiom in 50 to leave out: refused (see below).

Measured on the pool (default settings, one thread, busy host, one run each, before the second threshold):

- 755 files have an axiom to leave out, 441 have 300 or more. In all 755 the five diagnostics of the
  conversion are equal with and without them. The two refusals that the first version did not have
  cost 7 files, none with 300.
- In 369 of the 441 the rest is in the EL fragment, and the saturation shows which fillers have members. In
  49 of the other 72 a checked model does, 13 finish neither with nor without in 150 s, and 1 is refused
  up front. 11 were classified in full after the run on `K` (`ore_ont_5218` was cut before that ended):
  `13690` has an empty filler, in `13482` the consistency of `K` stays undetermined, and in nine outside
  the fragment the models lack a member. That costs up to the time of the run on `O` again: `3733` 69 to 80, `13690` 1.7 to 2.1, `11745`
  80 to 152, `3575` 74 to 143, `5857` 74 to 119.
- Of those with 300, 23 have less than one axiom in 50 to leave out. They gained nothing and took at least 640
  instead of 480 CPU-s, three about twice as long. Hence the second threshold.
  With it they take what they take without the option. `5857` is not among them and stays slower.
- 419 of the 441 finish with and without (limit 150 s), all with the same content, in 2,223 instead of
  3,093 CPU-s. Another 5 finish only with the option: `ore_ont_7246` 11, `7507` 14, `345` 20,
  `15203` 32 and `8737` 34 CPU-s, and not in 245 without it (the first four not in 900). Large gains among the 419: `16744` 239 to 35,
  `955` 137 to 6, `14742` 132 to 6, `12351` 92 to 32, `12387` 60 to 7. Where little is gained the scan and the
  copy show: `ore_ont_12898` (3.4 million axioms) 70 to 91, `10125` 30 to 31.
- `consistent` is the same in all. In 16 files the check of `O` gave up (`consistency_undetermined`) and that of
  `K` did not, so the result says `relies_on_trusted_consistency` instead. In 20 a checked model proves what the
  run on `O` trusts.
- Random ontologies, 2,568 with assertions, `⊤ ⊑ A`, data that needs cases and pigeonholes, with pair limits
  of 1, 5 and 300 ms, with the default settings and without the two new ones, and 4,800 of the older ones at
  5 ms: nothing that HermiT does not entail, no miss under `completeness_guaranteed`, no consistency flag
  lost where HermiT says inconsistent. The differences left are searches that a limit cuts, and repeats show
  them in both arms. Hard pigeonhole files can take twice as long, for the second run.
- In 49 of the 2,568 the result trusts the consistency where the run on `O` proves it: there an axiom that was
  left out (such as `B ⊑ ∃r.B`) makes the wedge block, and then the main tableau decides. It claims less than
  it could, nothing wrong. It happened in no pool file.
- The scan of a refused file takes well under 1 s; with 3.4 million axioms (`12898`) about 1 CPU-s.

## Changed after the review

The first version admitted `B ⊓ {a}`; its proof said that an intersection with one name has a member,
which is false with an individual beside it. Its table did not say what happens to the filler of `=n`
or to the class of a key. It said that no failing case for `∃r.Self` was known (case 10 is one), that the
shared model certifies the same number of classes, and that `incomplete` covers an undecided filler.

The second review found that the domain of a data property is a class expression too, that
`data_case_split_risk` can depend on a dropped axiom, and that the note gave a bound on what a missed
empty filler costs that does not hold.

The third review, of the code, found that a result with undecided fillers can say less than the run on `O`,
also about consistency (C4), and that a filler with a reserved name was never seen to be empty.
