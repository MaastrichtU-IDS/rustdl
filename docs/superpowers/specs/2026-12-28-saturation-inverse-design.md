# Inverse roles in the saturation engine

**Date:** 2026-12-28 · **Flag:** `RUSTDL_SAT_INVERSE`, default OFF at first; since the version after 0.9.0 ON in `classify` and `consistent` (`=1`: every command, `=0`: off) · **Step 1 of 2**
(step 2 is union elimination and is only kept possible here).

## Problem

`X ⊑ ∃R.B` is stored as an edge from `X` to the one node `B`, shared by every creator. What `X`
says about its successor through an inverse (`∃S.C ⊑ D`, `R ⊑ S⁻`, `X ⊑ C`, so the successor is in
`D`) has no place to go: writing it on `B` would claim it of every `B`. On full Uberon this costs
48 of the 169 missing pairs and 352 of the 495 unsatisfiable classes
(`~/rustdl/corpus/uberon-2026-12-27/verify/report.md`).

## Choice

| | what | verdict |
|---|---|---|
| (a) | contexts as ordinary synthetic classes `B ⊓ D₁ ⊓ …` in the present engine | sound and simple, but the engine copies every subsumer and every (chain-closed) fact onto each class, and chains spread an edge to a context to all ancestors. Too heavy at Uberon's size. |
| **(b)** | **own module; contexts store only what they have beyond the shared row of their filler; run after the saturation, results fed back, repeated to a fixpoint** | **chosen** |
| (c) | more static triggers like `lower_inverse_forall_triggers` (#180) | only covers what is known before the run (`∀R.K` keys). A successor's facts depend on the derived subsumers of its parent. Kept, and used as input. |

From the shared model (`owl-dl-verify/src/shared_model`) I take two ideas, not code: a context is
keyed by its filler plus the facts told to it, and facts nothing can use are left out of the key.
Its code makes choices, merges and copies, and works on its own props, so its labels are not
derivations. Its automata live above this crate in the dependency order.

The calculus is Kazakov's for Horn SHIQ (IJCAI 2009), on the engine's normal form: contexts are
conjunctions of classes, and the rule with inverses is
`M ⊑ ∃R.N, M ⊑ ∀R.A ⟹ M ⊑ ∃R.(N ⊓ A)`, with `∃S.C ⊑ D` read as `C ⊑ ∀S⁻.D`.

## Rules, compiled once (`inverse.rs`, `compile`)

First `rewrite` adds what the lowering has no rule for in a form it has: an axiom with an anonymous
inverse also with a (declared or new) name for it, `C ⊑ ∀R.D` with a complex `C` or `D` also into `∃R⁻.C ⊑ D`, and
`DisjointClasses` of expressions into `Cᵢ ⊓ Cⱼ ⊑ ⊥`. The original axioms stay, so the flag never loses an answer.

Everything is a **signed trigger** `∃σ.G ⊑ H`, `σ` a role or an inverse, `G` a class or ⊤:

- each existential trigger and domain as it is; `Range(R, C)` as `∃R⁻.⊤ ⊑ C`;
- each key for `∀R.K` as `∃R⁻.Key ⊑ K`;
- the key for `∃S⁻.E` (an anonymous inverse) as `∃S⁻.E ⊑ Key`, and the edge `Key ⊑ ∃S⁻.E`;
- a role that can have no edge as `∃r.⊤ ⊑ ⊥`;
- `C ⊑ ∃R.Self` as `C ⊓ G ⊑ H` for each trigger that `R` or `R⁻` matches.

Role inclusions are the signed hierarchy (declared inverses, symmetry, inverse sub-roles).
**Chains and transitivity**, in both directions and of any length, are compiled away, so contexts
only need the told edges. For a trigger `∃ρ.C ⊑ D` with chains below `ρ`:
`E = ∃ρ.C` and `L = ∀ρ⁻.E` are new classes with

- `∃ρ.C ⊑ E ⊑ D`, `C ⊑ L`, `∃ρ.L ⊑ E`;
- `ρ∘ρ ⊑ ρ`: `E ⊑ L`; `ρ∘σ₂…σₙ ⊑ ρ`: `∃σ₂…∃σₙ.L ⊑ L`;
- `σ₁…σₙ₋₁∘ρ ⊑ ρ`: `∃σ₁…∃σₙ₋₁.E ⊑ E`; any other `σ₁…σₙ ⊑ ρ`: `∃σ₁…∃σₙ.L ⊑ E`;
- the `L` of a transitive `ρ` is needed for such a `σ₁…σₙ` too: more `ρ` can follow its end;
- for `τ ⊑ ρ` with own chains, the same for `τ`, and `E(τ,C) ⊑ E(ρ,C)`.

The inner `∃σᵢ` are compiled the same way. A reflexive `r ⊑ σ` adds `G ⊑ H`. The engine does not
get the new classes and triggers: it has its own chain rules, and the copies would cost it more
than the contexts themselves.

## Contexts (`run`)

A context `(B, P)` stands for the class `B ⊓ ⨅P`. It stores `Δ`, its subsumers beyond the row
`S(B)`. A class `X` of the engine is the context `(X, ∅)`. Its edges are the told edges of all its
subsumers. `(B, P)` also reads what `(B, ∅)` has gained in the same round (it is its *heir*).

1. *Close.* `Δ` is closed under the engine's rows, conjunctions, disjointness and emptiness.
2. *Push.* For an edge `(R, T)` of context `c`: `P = {H : ∃σ.G ⊑ H, R⁻ ⊑ σ, G ∈ c}` without
   `S(T)`. If `P` is not empty, `c` gets the edge `R` to context `(T, P)`, created on demand.
3. *Return.* If `(T, P)` has `G` in `Δ`, or is empty: `H` for `∃σ.G ⊑ H`, `R ⊑ σ`, or ⊥, goes to
   `c`, for each `c` with that edge and no other.
4. *Feed back.* What `(X, ∅)` gained is given to the engine as `X ⊑ H` or `X ⊑ ⊥`, and the engine
   runs on. The contexts are built again from the new rows only if one of its rules that the
   contexts lack gave something new (`beyond_contexts`).

**Why one round is enough without such a rule.** Let `L(c)` be all that rules 1 to 3 give a
context. If `X ∈ L(c)`, then `c` has the edges of `X` and pushes all that `X` pushes, so
`L(X) ⊆ L(c)`: each context below a child of `X` has one below a child of `c` with at least the
same `P`. So with rows that have grown by parts of `L`, the same rules give the same `L`. Every rule
of the engine that is not marked is one of these three, or a chain that is compiled into them. So
all it draws from the results was in `L` already, also for the classes the round does not report
because nothing wants them. The unit tests run one more round each time and check that it finds
nothing about a class of the input; so did a run over 11,000 random ontologies. This check found
three gaps that further rounds used to hide, all closed: the `L` above, a marker given by an
axiom that was taken for the sign of an edge, and two edges left out in favour of each other.

If a parent learns more it moves to a context with a larger `P`. The old one stays true.

Left out as they cannot change a result: heads that cannot lead to a clash, a new edge or a new
result (`inverse/wanted.rs`, a backward search before each round, separately for what is pushed
and for what a class gains; it only ever errs towards keeping more); an edge to
`T` when another reaches a subclass of `T` over a sub-role; the edge of a marker `M = ∃R.C` that the
class has because of another edge, if the target of that one is known to have the edge of `M` or
again one instead of it. Without the backward search Uberon's human view took 342
CPU-s; with it 40.

## Soundness

Let `I` be a model. Interpret each synthetic class as its definition (`E`, `L` as above). All rows,
conjunctions, triggers and edges of the engine are then true class inclusions in `I`. Claim: each
statement of a context `(B,P)` holds for every element of `Bᴵ ∩ ⋂Pᴵ`, and each edge `(R,(T,P'))`
of `c` says that every element `x` of `c` has an `R`-successor in `Tᴵ ∩ ⋂P'ᴵ`.
By induction: *close* uses inclusions only. *Push*: `x ∈ c` has an `R`-successor `y ∈ T`; as
`R⁻ ⊑ σ`, `y` has the `σ`-successor `x ∈ G`, so `y ∈ H`, for all `H ∈ P'` and the same `y`.
*Return*: that `y` is in `(T,P')`, so in `G`, and `x ∈ H` by `R ⊑ σ`. ⊥ in `(T,P')` means there is
no such `y`, so no `x`. Nothing is ever written on `T` itself or on another context of `T`.
Leaving things out, or stopping early, only loses results.
The compiled rules hold for these `E` and `L`: e.g. `x ρ y σ₂ z`, `z ∈ L` gives `x ρ z`, so
`x ∈ E`, for each `x`: `y ∈ ∀ρ⁻.E = L`.

## Termination and bounds

`P` is a subset of the finitely many heads, so there are finitely many contexts, in the worst case
exponentially many. What is derived before a stop stays, and it is always told:

| bound | default | signal |
|---|---|---|
| contexts of a round, `RUSTDL_SAT_INVERSE_MAX` | 30 for each class and existential fact, at least 100,000, at most 4,000,000 | `bound` |
| memory of a round, by an estimate | 4 kB for each context allowed, at most 4 GB (with `RUSTDL_SAT_INVERSE_MAX`: 1 kB) | `bound` |
| classes made from chains (full Uberon: 141,440) | 500,000 | `bound` |
| a role that comes up again inside its own chains (irregular role boxes only) | once | `bound` |
| rules made by the compilation | 5,000,000 | `bound` |
| what is written for pairs of members of one axiom (disjoint and not all named, or equivalent to a universal) | 1,000,000 | `bound`; none is written then |
| object properties, since their hierarchy is a table with a bit for each pair | 30,000 | `bound`; the module does nothing |
| the time limit of the caller | none | `deadline` |

The bound on contexts follows the size, because 30 axioms are enough for millions of contexts (each
of `B0`…`B20` passed down through two inverse roles). Full Uberon needs 731,518 contexts
and 2.2 GB, the bounds give it 2.6 million and 4 GB. Of 1,920 ORE files `ore_ont_11553` comes closest,
with 163,014 of 879,000 contexts (three did not finish their closure in 180 s, so they made none).

`consistent` allows at most 250,000 contexts and 250 MB, since the
closure only helps it: its answer comes from the other engines. `RUSTDL_SAT_INVERSE_MAX`, if set,
holds there too. With a time limit it keeps the full bounds.

No step of the compilation is a product of two sizes of the input any more. A class of its own for each role, "has a
loop on r", stands between `C ⊑ ∃r.Self` and the triggers on `r`: `C ⊑ L_r`, `L_r ⊑ L_s` for the
roles `s` above, `L_s ⊓ G ⊑ H`. What is left (rules for each pair of a trigger and a name below an
inverse role, chains nested in chains) counts against the bound on rules or on classes, and looks
at the clock. The edges of a class are thinned out through an index over their targets if there are
more than 64.

`deadline` and `bound` are counted per process (`saturation_inverse_cuts` in every JSON output, a
note on stderr, a function in Python). For `classify`, a deadline cut also sets `incomplete`.

The time limit is an `InverseDeadline`, a value of the thread, since most saturations are deep
inside calls that have no limit for them. The contexts of a saturation take at most half of the
time left, and what the engine then draws from their results half of the rest, so that the tableau
keeps some. With `--saturation-only` these are nine tenths, and all. After a cut the later saturations of the
same scope do not try again. (The end of a shorter time set inside a longer one does not count
for the longer one.) The reason: the compiled classes alone make the engine's own run on Uberon
twice as long. A cut here does not count as a cut
preparation: the closure under all other rules is complete, and the command goes on with it. Only if
the engine's run after the contexts was stopped, its rows may not be transitive, so `classify`
then reads the direct supers off without relying on that.
Not covered: a saturation on another thread, and the time that the engine itself needs with
`--saturation-only`, which has no limit without the flag either.

With SWRL rules, `classify` closes the ontology with the rules lowered to axioms, and then, if the
rules cannot change the classes, the one without them. The flag works on both: the lowered rules are
axioms like others here.

A command can saturate more than once (`classify` does so again for the wedge's seeds and in the
consistency check), and each time the contexts are built again. To share them is left for later.

## Where it applies

`saturate`, `saturate_with_deadline`, `saturate_with_exists_facts`, `saturate_for_realize`, the
seed base. All read the result as entailed subsumptions and empty classes, so all are safe. No gate
looks at the flag, so no completeness claim changes. The extra classes are synthetic ids above the
user classes, which every caller already skips.

**Proofs.** While proofs are recorded the module does not run. A `prove` of such a subsumption
then finds no trace and says so (or falls back to a justification).

Not covered: functional and `≤n` merging in contexts, nominals in contexts beyond being fillers,
role disjointness, a trigger with guard ⊤ on a reflexive role (⊤ ⊑ H), and `∃R.F` with `F` a
negation or a nested universal.

## Step 2: unions (`RUSTDL_SAT_UNION`)

Off by default (`inverse/unions.rs`). It needs the contexts, so `RUSTDL_SAT_UNION=1` turns on all of the above
as well, whether or not `RUSTDL_SAT_INVERSE` is set; both flags together are the same as this one alone. It
also works for an ontology without inverse roles, or without any role.

Most of the 121 subsumptions that full Uberon still misses after step 1 are below `UBERON_0010000`
(multicellular anatomical structure), whose only unions are the domain and the range of `RO_0002207`
(directly develops from), `CL_0000000 ⊔ UBERON_0010000`: a class with such an edge is one of the two, and
what the edge or a neighbour says rules out the cell.

*Rule.* A union `S ⊑ D₁ ⊔ … ⊔ Dₙ` holds in a context that has `S`. `Dᵢ` is out if

1. `Dᵢ` is empty, or clashes with members of the context (disjoint classes, or a conjunction ⊑ ⊥); or
2. the case, the context `(B, P ∪ {Dᵢ})`, is empty. It is a context like any other, with edges, pushes and
   returns, and stands for `B ⊓ ⨅P ⊓ Dᵢ`. What it derives stays in it.

The last member left goes into `Δ`; none left empties the context.

*Naming* (`name`, before the lowering). Rules and contexts know only classes. So the unions of right sides
are collected from the axioms, also below `⊓`, `∃`, `≥` and `∀`, from domains, ranges, equivalences and
`DisjointUnion`, after negation normal form (`¬(X ⊓ Y)` is a union), and `C ⊓ ¬X ⊑ D` is read as
`C ⊑ D ⊔ X`, since the conversion writes covering axioms this way. A member that is not a class gets a name `N ≡ D`,
a complex left side one with `C ⊑ S`, and a filler, domain or range with a union in it one with
`N ⊑ D`. The names are classes `urn:rustdl:union …` of the rewritten copy only, numbered after those of the
input, so no caller sees them. The union is kept as a list beside the ontology, not read back from the
lowered rules, which leave out what they cannot express. The engine's own rules for unions do not take the ones that
only the names made atomic: it did without them before, and with them its run on the human view of
Uberon takes twice as long.

*Order of work.* First everything is derived that needs no case, with rule 1. Then, for each context with an
open union, one case at a time is opened and worked off, until the union is decided or two of its
cases are known not to be empty. A union is not looked at if more than one of its members can never be ruled out
(`decidable`, part of `find_wanted`: no class above it can clash with anything a context can have). When a case
gets empty, its context, and the heirs of that context if it is a class, look at their unions again (`waiters`).

*Where.* The contexts of classes are always split. Those of successors are too if there are
at most 100,000 contexts before the first case (`RUSTDL_SAT_UNION_EVERYWHERE`); this is a count, so the
result is the same every time. Of 139 ORE files the largest has 53,490 contexts in the end, and
splitting everywhere costs nothing that can be measured there. On full Uberon (730,703 before the first
case) it runs into the memory bound at 1,440,395 contexts, after 738 CPU-s instead of 443, without having found more. If a union is left open for this reason, it is told (`classes_only`).

*Depth.* A case, and what is reached from it, is not split again. So `(B, P)` as a case and `(B, P)` as what a parent
pushes are not the same: the second is split. They are kept apart by a mark in the key (`inner`), so that
what a context derives depends on its key alone, not on which came first. With classes only, no context
of a successor is split, the two would be the same, and they are shared. The engine has cases of its
own for a union of classes right above a named class, which can add a level there.

*Soundness.* The names are interpreted as what they stand for: every model of the input is one of the copy.
In the induction of "Soundness" above, `x ∈ c` has `S`, so it is in some `Dᵢ`. If `Dᵢ` clashes, or if
`(B, P ∪ {Dᵢ})` is empty, `x` is not in that one. So it is in one of the others. This needs three things, and
each has a test that fails without it:

- all members are there. A union is listed only as a whole: a member that the engine cannot express gets a name of
  which it knows little, so it stays in. (The conversion drops an axiom with a part that it
  cannot convert as a whole, too.)
- only derived emptiness counts. A case that was not finished, or not made because of a bound, is not empty.
- a case counts for its own context, and one of a class also for the contexts of this class, which are
  subsets of it; never the other way round.

A case that depends on its own context needs no care, since emptiness is only concluded from finished
derivations, and all of them are monotone.

*One round.* The rows and edges that a case has of other classes are those from before the round. What a
round adds to them could rule out more in a further one, which is not tried, except where step 1 does so.

*Bounds.* Cases count for `RUSTDL_SAT_INVERSE_MAX`, the memory estimate and the deadline. After a
cut, what is derived stays. At a bound, the closure has at least what step 1 alone gives at the same bound: if the cut came
before the first case, where the names may be what was too much, the saturation is run again without them.
Naming itself stops after writing 1,000,000 members and axioms, which also counts as a cut. At a deadline there is no
time for a second run. If it comes before the first case, only what the engine finds without contexts is sure to be there.

| `saturation_union_cuts` | meaning |
|---|---|
| `bound` | stopped at a bound |
| `deadline` | stopped at a deadline |
| `classes_only` | a union was left open in the context of a successor, as there are too many contexts |

`saturation_inverse_cuts` counts only cuts before the first case.

*Not covered*, besides a second level of cases:

- What all open cases have in common. This is the one subsumption that Uberon still misses for the lack of a
  rule for unions (`UBERON_0010801 ⊑ UBERON_0010377`). The other three, and the nine empty classes, need counting (`≤n`).
- A member that is out by what it tells the parent. `A ⊑ ∃r.B`, `B ⊑ D₁ ⊔ D₂`, `∃r.D₁ ⊑ E`,
  `Disjoint(A E)`, `∃r.D₂ ⊑ F` entails `A ⊑ F`: `(B, {D₁})` is not empty, but no `A` can have it as
  successor. The parent would have to push that `D₁` is out.
- Unions in the assertions about individuals.

## Evidence

Named negative tests (one parent's push must not reach another's successor), one sabotage per rule
and side condition, 11,000 random ontologies against HermiT (no wrong positive; HermiT misses a
consequence in two, H16 in `docs/assurance/oracle-defects.md`), and Uberon against KM:

| `--saturation-only` | flags off | `RUSTDL_SAT_INVERSE` | `RUSTDL_SAT_UNION` |
|---|---|---|---|
| full Uberon: missing of KM's subsumptions | 169 | 121 | 4 |
| full Uberon: missing of KM's 495 empty classes | 495 | 143 | 9 |
| anything KM does not have | 0 | 0 | 0 |
| full Uberon: CPU-s, GB, contexts | 54, 0.4 | 399, 2.9, 730,703 | 443, 3.1, 860,589 |
| human view of Uberon: CPU-s | 13 | 27 | 27 (99 subsumptions more) |
| ORE files (of 139) with more than the column before | | | 15, with 247 subsumptions |
| random Horn ontologies with the full answer | 2,703 of 5,384 | 4,864 of 5,384 | |
| random ontologies with unions, with the full answer | | 3,325 of 5,231 | 3,867 of 5,231 |

For unions, 5,600 random ontologies (with disjointness, inverse, functional and transitive roles, chains, cardinalities,
nominals, rules, and 1,200 of them with data ranges) were compared with HermiT: no wrong positive. A
case decided a union in 574 of them. 23 faults put into the rules, one at a time, each fail a named test.

| cost of `--saturation-only` with the flag on | before | now |
|---|---|---|
| full Uberon | 882 CPU-s, 7.5 GB | 499 CPU-s, 2.8 GB |
| rounds | 2 | 1 |

The closure on Uberon is the same as before, and one more round, run as a check, finds nothing.
Uberon has 730,434 contexts and an estimate of 2.2 GB for the round. An input made to blow up (22
independent choices) stops at the bound with 3.5 GB.

`r∘q∘r ⊑ r` cannot be mistaken for transitivity: the conversion splits longer chains into two.
