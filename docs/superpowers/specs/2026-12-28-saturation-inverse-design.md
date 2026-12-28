# Inverse roles in the saturation engine

**Date:** 2026-12-28 · **Flag:** `RUSTDL_SAT_INVERSE=1`, default OFF · **Step 1 of 2**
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
inverse also with a (declared or new) name for it, `C ⊑ ∀R.D` with a complex `D` also into `∃R⁻.C ⊑ D`, and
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
| contexts of a round, `RUSTDL_SAT_INVERSE_MAX` | 4,000,000 | `bound` |
| memory of a round, by an estimate, 1 kB for each context allowed | 4 GB | `bound` |
| classes made from chains (full Uberon: 141,440) | 500,000 | `bound` |
| a role that comes up again inside its own chains (irregular role boxes only) | once | `bound` |
| rules made by the compilation | 5,000,000 | `bound` |
| what is written for pairs of members of one axiom (disjoint and not all named, or equivalent to a universal) | 1,000,000 | `bound`; none is written then |
| object properties, since their hierarchy is a table with a bit for each pair | 30,000 | `bound`; the module does nothing |
| the time limit of the caller | none | `deadline` |

`consistent` allows a sixteenth of the contexts and of the memory (250,000 and 250 MB), since the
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

## Step 2

Not started. Of the 121 subsumptions that full Uberon still misses, 117 are below
`UBERON_0010000` (multicellular anatomical structure). The only unions with that
class are the domain and the range of `RO_0002207` (directly develops from), both
`CL_0000000 ⊔ UBERON_0010000`: a class with such an edge is one of the two, and what the edge or a neighbour says rules out the cell.

*Rule.* A union `c ⊑ D₁ ⊔ … ⊔ Dₙ` belongs to a context like any other fact, from a subsumer, a
domain, or a push over an edge (a range). `Dᵢ` is out if

1. `Dᵢ` clashes with a member of the context: the engine's forced disjunct (`process_subsumer`),
   which the contexts do not have yet; or
2. the context `(B, P ∪ {Dᵢ})` is empty. This is an ordinary context here, with the edges, pushes
   and returns of any other, so it needs no new kind of object: `B ⊓ ⨅P ⊓ Dᵢ` is what it stands for.

The last one left goes into `Δ`; none left empties the context. Without a single one left, what all
`(B, P ∪ {Dᵢ})` still open have in common is entailed too (the consequence form, `⨅` of the
cases), which Uberon probably does not need. Both are sound by the argument above, as a case
context is a context: `x ∈ c` is in one of the `Dᵢ`, and not in one whose context is empty.

*What must change.*

- The rules must take unions: from the domain, the range and the right side, with named or
  auxiliary members. Those with a trigger as guard become pushes with a union as their head.
- `find_wanted` must go through a union: each `Dᵢ` is wanted where one of the others is, or a clash.
  This is what keeps the case contexts few, and the part most likely to go wrong. Too little is an
  incompleteness, never a wrong answer.
- A case context that gets empty must wake the contexts that wait for it, as `parents` do now.
- A case that depends on its own context (`c` waits for `(B, P ∪ {Dᵢ})`, whose child pushes back)
  needs no care: emptiness is only ever concluded from finished derivations.
- The one-round argument must be made again. `L` stays monotone, but the engine's own unions
  (`beyond_contexts` today) could then be dropped from the list.

*Out by what it tells the parent.* `A ⊑ ∃r.B`, `B ⊑ D₁ ⊔ D₂`, `∃r.D₁ ⊑ E`, `Disjoint(A E)`,
`∃r.D₂ ⊑ F` entails `A ⊑ F`: `(B, {D₁})` is not empty, but no `A` can have it as successor. Neither
1 nor 2 sees this, and `(B, ∅)` is shared with parents for which `D₁` is possible. So it is a fact
about the edge, and the parent has to push it:

3. Let `x` be a context with an `r`-edge to `d = (B, P)`, and `Dᵢ` a member of an open union of `d`.
   If `x` together with all that the case `(B, P ∪ {Dᵢ})` gives back over `r` is empty, `x` pushes
   `Nᵢ` onto that edge, a new class with `Nᵢ ⊓ Dᵢ ⊑ ⊥`. The edge then leads to `(B, P ∪ {Nᵢ})`, where
   rule 1 excludes `Dᵢ`, `D₂` is left, and `F` comes back.

It is sound: an `r`-successor in `Dᵢ` would put `x` into an empty class, so the successors
of `x` that the edge stands for are not in `Dᵢ`, which is what `Nᵢ` says. `Nᵢ` belongs to `Dᵢ`, not to
`B`, so that parents share these contexts as well. "Empty" is first tested by the
clashes of what comes back with the members of `x`, without a context for it; the full test is
the case `x ∪ {what comes back}`. `find_wanted` must know that a head is wanted at a base
if it clashes there with something, for the sake of an open union of a child. This shape needs no
inverse role at all, so the module must also run for ontologies that have unions and no inverse role.

*How contexts multiply.* A context with one open union of `n` members gets up to `n` cases. A case
has more than its context, so it pushes more, and its successors are new contexts too, with successors
and open unions of their own. So there is no bound like `1 + Σ nᵢ` for each context, not even
without cases inside cases: one case can lead to a copy of all that is reachable from it. The
only true bound is the one on all contexts of a round. To keep the numbers low: only wanted
unions, rule 1 before 3 before 2, no cases for a union with a member that the context has, and
a limit on the depth of cases, at first 1.

*A case that is an ordinary context as well.* `(B, P ∪ {Dᵢ})` can also be what some parent pushes. Both
stand for the same class, but the limit on the depth does not treat them alike, and whichever
came first would decide. So the depth is part of the key, `(B, P, k)`: classes have `k = 0`, a successor
has the `k` of its parent, a case that of its context plus 1, and with `k` at the limit no
union is split. Neither wins; they are two contexts, and what each derives depends on its key alone,
not on the order. A context at the limit must not take over what its twin with a smaller `k` has
found, since that would bring the order back. The price is that such twins are worked out twice,
and the experiment should count them. (After a cut by a bound or the time, what is found does depend
on the order, as it does today.)

*Bound and signal.* All contexts of any `k` count for `RUSTDL_SAT_INVERSE_MAX`, the memory
estimate and the deadline, with the same signals. A union that the limit on the depth leaves unsplit
loses something in the same way, so it must count as `bound` too, or have its own count. After a cut,
a case that is not finished is taken as not empty, so its member stays open.

*Expected cost on Uberon.* Not measured. 118 lines of the file have a union, and 89 axioms an `∃`
over `RO_0002207`, its sub-role `RO_0002495` or its inverse; their subclasses inherit it. Per case context the cost is known: step 1 needs about 0.4 ms and 3 kB for each of its
730,434 contexts. If a tenth of them had one open, wanted union of two members, that is 146,000 more
contexts, a fifth more time and memory for the round. If `find_wanted` lets most unions through, it
is a multiple and the bound cuts it. This also leaves out the successors of the cases.

*The experiment.* The first step only counts, before any rule is written, on full Uberon:

- the contexts with an open, wanted union, and the members of those unions that are not out by
  rule 1;
- of these, the cases that are new keys, the contexts that are reached from cases only, and the twins
  `(B, P, 0)` and `(B, P, 1)`, by making the contexts without using what they find;
- for rule 3, the edges `x → d` where `d` has an open union and a trigger `∃σ.G ⊑ H`, with `r ⊑ σ` and
  `Dᵢ ⊑ G`, has a head `H` that clashes with a member of `x`; how many `(x, Dᵢ)` this excludes, how many
  unions have one member left then, and how many contexts `(B, P ∪ {Nᵢ})` that makes.

The 143 empty classes still missing have not been traced to unions one by one.

## Evidence

Named negative tests (one parent's push must not reach another's successor), one sabotage per rule
and side condition, 11,000 random ontologies against HermiT (no wrong positive; HermiT misses a
consequence in two, H16 in `docs/assurance/oracle-defects.md`), and Uberon against KM:

| `--saturation-only` | flag off | flag on |
|---|---|---|
| full Uberon: missing of KM's subsumptions | 169 | 121 |
| full Uberon: missing of KM's 495 empty classes | 495 | 143 |
| anything KM does not have | 0 | 0 |
| random Horn ontologies with the full answer | 2,703 of 5,384 | 4,864 of 5,384 |

| cost of `--saturation-only` with the flag on | before | now |
|---|---|---|
| full Uberon | 882 CPU-s, 7.5 GB | 499 CPU-s, 2.8 GB |
| rounds | 2 | 1 |

The closure on Uberon is the same as before, and one more round, run as a check, finds nothing.
Uberon has 730,434 contexts and an estimate of 2.2 GB for the round. An input made to blow up (22
independent choices) stops at the bound with 3.5 GB.

`r∘q∘r ⊑ r` cannot be mistaken for transitivity: the conversion splits longer chains into two.
