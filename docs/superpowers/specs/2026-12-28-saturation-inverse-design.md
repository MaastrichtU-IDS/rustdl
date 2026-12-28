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
4. *Feed back.* What `(X, ∅)` gained is given to the engine as `X ⊑ H` or `X ⊑ ⊥`; the engine runs
   on; the contexts are built again from the new rows, until nothing is new, or until each class
   only gained what its context had already (`settled`).

If a parent learns more it moves to a context with a larger `P`. The old one stays true.

Left out as they cannot change a result: heads that cannot lead to a clash, a new edge or a new
result (`inverse/wanted.rs`, a backward search before each round, separately for what is pushed
and for what a class gains; it only ever errs towards keeping more); an edge to
`T` when another reaches a subclass of `T` over a sub-role; the edge of a marker `M = ∃R.C` that the
class has only because of another edge. Without the backward search Uberon's human view took 342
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
exponentially many. Bounds: `RUSTDL_SAT_INVERSE_MAX` contexts per round (default 4,000,000), a cap
on compiled classes, a nesting limit for irregular chains, and the caller's deadline. At a bound,
what is derived stays, and `Subsumers::inverse_cut()` is true; `--saturation-only` prints a note.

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

A union `c ⊑ D₁ ⊔ …` belongs to a context like any other fact. `Dᵢ` is refuted if the context
`(B, P ∪ {Dᵢ})` is empty, which is an ordinary context here. The last member left goes into `Δ`.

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
