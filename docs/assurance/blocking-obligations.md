# When does a blocked completion graph give a model?

Part C of [#363](https://github.com/MaastrichtU-IDS/rustdl/issues/363), audited at
[`08daed4`](https://github.com/MaastrichtU-IDS/rustdl/tree/08daed4c3bfa8ad49450c8673f3f7c40788d6fe1)
(post-0.8.2). This covers the main tableau and the hypertableau used as a shortcut
(the wedge). It is a proof plan with one restricted lemma and executable
counterexamples. No general model theorem has been established for either engine.

**The first open question for a reviewer is what can observe a replacement.**
Even identical labels on a child and its parent can hide a constraint at the
grandparent. Conversely, an incomplete model check can flag a satisfiable
input. The [examples](#counterexamples-and-controls) distinguish those cases.

## Reference procedure and claim

For the common SHOIQ fragment, compare the main engine with Horrocks and
Sattler's [tableau procedure](https://staff.cs.manchester.ac.uk/~sattler/publications/shoiq.pdf)
(pair blocking, safe neighbours, pruning and nominal introduction). For the
wedge use Motik, Shearer and Horrocks' [hypertableau procedure](https://arxiv.org/pdf/1401.3485)
for SHOIQ+, in particular the path interpretation in Lemma 6, termination in
Lemma 7 and the decision procedure in Theorem 1. These references include
restrictions on the inputs, transformations, rule applications and merges.
A RustDL route needs a correspondence for each of those steps. Neither
reference by itself covers arbitrary OWL property chains, RustDL's subset
tests or its bounded searches. Running with the wedge disabled still uses
main-tableau blocking.

Let $F$ be the original ontology with the query assumption added. For a class
test add $C(a)$, for a subsumption test add $(C \sqcap \neg D)(a)$, using a fresh
individual $a$. For consistency add nothing. Write $T$ for the prepared
problem and $G$ for a final branch.

1. **Model direction.** To justify a definitive `Sat`, construct an
   interpretation $U(G)$ satisfying $T$, then project it to a model of $F$.
   This requires preserving the query and all relevant source axioms.
   A dropped restriction can break the projection even with perfect blocking.
2. **Refutation direction.** To conclude `Unsat`, require that a model of $F$
   would give a model of $T$, each expansion preserves at least one satisfiable
   alternative, and every alternative closes by a justified clash. A bad copy
   refutes that proposed witness only. A refusal to block creates work.
   Neither can close the branch.
3. **Termination.** Separately prove that fair expansion, merging, pruning and
   reactivation cannot regenerate work indefinitely. Earlier blockers order
   the links in one finite graph. They give no bound on successive graphs.
   A stall, cap or timeout supplies neither a clash nor a model.

For a classification that reuses a single witness to reject multiple
subsumptions, the projected witness must falsify **each** rejected inclusion.
Absence of a label in a partial graph is insufficient. See the
[completeness ledger](completeness-guarantee-ledger.md) and
[query ledger](query-surface-ledger.md) for what callers actually receive.

## The replacement obligation

Let $y$ with parent $p$ be blocked by $x$ with parent $q$. Write $L$ for
labels and $E$ for all effective directed roles on an edge, including inverse
and hierarchy consequences. The generating role alone can omit derived edges.
Work modulo merges, retaining disequalities. In the proposed unravelling
each anonymous occurrence has its own path identity. The occurrence replacing
$y$ takes its expansion from $x$ and has $p$ as its predecessor.
Named individuals must retain their interpretation across all paths.

The target for **every** lowered clause $B \to H$ and assignment $s$ is

$$
U(G),s \models B \quad\Longrightarrow\quad U(G),s \models H.
$$

An empty head prohibits the body. A disjunctive head needs a satisfied
alternative. For a number restriction count the distinct **domain elements**
in $\{v \mid (u,v) \in R^{U(G)}, v \in C^{U(G)}\}$, including a qualifying
predecessor. Two paths using one template may supply two witnesses. Two
names for the same element supply one. Apply these tests after replacing
**all** affected siblings together.

For example, the main regime strengthens parent inclusion by requiring

$$
L(p) \cap \mathrm{Rel}(E) = L(q) \cap \mathrm{Rel}(E).
$$

For a fixed unary test in this set, this equality preserves the result of a
membership lookup when exchanging parents. To preserve its *semantic* truth,
one still needs the link between labels and the interpretation. To preserve
a whole rule, one must also show that all its other tests transfer. A rule
reading the grandparent is a concrete reason this last step can fail.

### A sufficient condition for a restricted fragment

Consider a nonempty rooted forest with finitely many child slots per node,
unary predicates and directed edge predicates only. Allow inverse readings.
Exclude shared individuals, equality between paths, self edges, edges outside
the tree and role composition. Fix the unary interpretation and complete edge
types, including negative information as required by the clauses. Assume
each slot selects a live expansion template (follow a finite blocker chain
if necessary), and that the root assertions hold.

Restrict clauses to a centre and its immediate neighbours. Each other
variable is bound by an edge to the centre. Heads inspect only these
unary and edge facts, identities within the star, or qualified counts and
existentials **at the centre** with unary fillers. For every reachable
pair of actual predecessor context and expansion template, including the
root case, form the star with its actual incoming edge and one distinct
occurrence per child slot. Use the selected children's types simultaneously.

**Lemma.** If every such star satisfies every clause for every local binding,
the path unravelling satisfies the clauses.

**Proof.** Take any occurrence and any binding making a body true there.
The edge atoms put every other variable in its star. Map each neighbour
to its slot or to the predecessor, preserving repeated bindings. This is a
bijection on neighbours, preserving edge directions, unary truth and hence
every qualified count. The local head holds by hypothesis and transfers
back along that bijection. This works at arbitrary finite depth, including
the root, so no finite depth cutoff is needed. A denial cannot have such a
binding. Together with the root assertions this gives a model of the stated
fragment.

The proof assumes exhaustive local checking. To use it for an implementation,
show that the concrete walk covers every reachable context, that the matcher
examines all relevant bindings and that the chosen types agree across adjoining
stars. A head demanding a successor of a neighbour can already escape the
argument. [The validator](../../crates/owl-dl-tableau/src/hyper/block_validate.rs)
has its own supported cases and budgets. Its `validated` count does not
discharge these premises for arbitrary input.

## Implementation obligations

**Covered** below means a named regression exercises a specific condition.
**Open** names a missing argument. **Counterexample** identifies a concrete
failure of a stronger claim. Test names are searchable in the linked modules
or the [CLI integration tests](../../crates/owl-dl-cli/tests).
The obligations apply to the graph used to answer the query, including retries.

### Main tableau

Read [the context and blocker scans](../../crates/owl-dl-tableau/src/lib.rs),
[the regime computation](../../crates/owl-dl-tableau/src/regime.rs) and
[generating rules](../../crates/owl-dl-tableau/src/rules.rs) together.

| ID and operation | Required invariant and implementation | Evidence and remaining work |
|---|---|---|
| M1. Ancestor or anywhere lookup | Require a well-founded candidate order, compatible generating roles, $L(y) \subseteq L(x)$ and $L(p) \subseteq L(q)$. A signature can reject a candidate but cannot establish inclusion. Check both `is_blocked_ancestor` and `is_blocked_anywhere`. | Covered by `anywhere_blocks_non_ancestor_earlier_node` and `pair_blocking_requires_parent_subset_too`. Open for arbitrary changes of representative and order after merges. |
| M2. Parent substitution | `ContextRegime::new` uses the parent flag, inverse reading and either no chains or an active encoding with gate lift. In that regime `parents_block` also requires equality on the concepts tested through the edge, including relevant counting complements. `edges_block` separately checks role sets when the flag and inverse reading are active, subject to M4. | `regime_does_not_block_when_parents_differ_on_a_read_concept` and `regime_blocks_when_parents_differ_only_on_an_unread_concept` cover both directions. Open obligation to enumerate every possible reader after query extension. |
| M3. Suspension and witnesses | In the regime a node below a direct block cannot supply an independent expansion. `suspended` excludes suspended blockers. `blocked_witness` protects nominal and guarded witnesses, with a tree-child exception. Prove any counted witness survives copying, retaining required distinctness. | `regime_refuses_a_suspended_blocker` and `a_nominal_never_counts_a_blocked_witness_in_every_mode`. Open for the general interaction of nominal sharing, merges and the tree-child exception. |
| M4. Chain encoding and fallback | Show that each non-simple reader is simulated by state labels, including late query concepts. An unencoded reader disables that lift. On eligible unencoded searches `edges_block` can accept one-sided coverage of chain superroles with extra witness checks. Prefix guards inspect bounded contexts. | `the_per_pair_surfaces_match_hermit_at_the_defaults` covers encoded cases. Counterexample to general fallback completeness in `four_edge_tail_miss_is_signalled_at_the_state_cap`. See [#674](../known-limitations/tableau-blocking-outside-regime.md). |
| M5. Deferred work | `generation_waits` defers generation around unresolved choices. `note_blocked_skip` keeps skipped work eligible on later incremental passes. Show that every live, newly unblocked generator has a witness or runs again even if only a distant blocker changed. | `late_requirements_and_indirect_inverses_in_every_mode` and `blocking_verdicts_follow_the_trail_across_generations` cover examples. Open for arbitrary rollback and scheduling. |

### Hypertableau wedge

In [HyperEngine](../../crates/owl-dl-tableau/src/hyper.rs), the default
double-blocking scan considers earlier candidates with the same generating
role. It starts with inclusion at both endpoints. Equal labels are a special
case. Setting `RUSTDL_HYPER_DOUBLE_BLOCK=0` removes the parent comparison, so any
argument relying on it must exclude that configuration.

| ID and operation | Required invariant and implementation | Evidence and remaining work |
|---|---|---|
| W1. Backward propagation | A surplus label on $x$ must neither enable an unmet consequence at $p$ nor depend on a fact present only at $q$. Under the default scoped guard, `parent_labels_match` requires equal parents for equal children. For strict inclusion it checks selected direct return rules via `may_deliver_parent_label`. | `stacked_return_obligations_and_controls` covers the [return variants](../known-limitations/wedge-stacked-delivery.md). `missing_parent_constraint` checks selected obligations even with equal parent labels (`im1_matches_hermit`). Arbitrary parent constraints remain open. |
| W2. Joint observation | Evaluate all copies at $p$ together. `joint_reader` can veto a candidate even before the equal-parent fast path for selected qualified maxima of one and multi-neighbour rules with denials or conclusions beyond the trigger. | `joint_readers_cover_blocker_chains_and_satisfiable_controls` and `copies_of_one_parent_are_read_together`. See the [reader coverage table](#coverage-of-effects-beyond-a-blocked-copy) for nested rules. Open for arbitrary bounds, repeated variables and indistinguishable local contexts. |
| W3. Identity and pruning | Preserve nominal uniqueness, counted witnesses and explicit differences after merges. Check `dead_blocker`, `prune_from`, `folded_sibling` and nominal visibility. A sibling merged into the parent cannot model a child known distinct from it. | `folded_sibling_765_rebuilds_hierarchy` and `a_merged_away_blocker_is_refused_only_in_a_nominal_pool`. Other merged candidates can still block without nominals. Their stale labels need a separate justification. |
| W4. Generation and rollback | Empty queues must imply every reachable existential and minimum has distinct qualifying witnesses. `note_blocked_gen` records skips with the nominal witness guard or opt-in `RUSTDL_WEDGE_REFIRE_ALL`. General re-firing defaults off. Restore consumed work or show that re-seeding covers it. | `an_unexpanded_at_least_head_is_invalid_without_any_block` and `stacked_delivery_is_detected_even_with_refiring`. A still-blocked node never wakes up. The scoped re-seed after backtracking is a separate open case described at `wedge_refire_all_enabled`. |
| W5. Lookup and undo | `blocked_scan_with`, `witness_still_blocks` and the read-only walk must agree on eligibility. An index must retain eligible candidates in order. Invalidate stale positive and negative decisions on growth, merge and restore. Preserve refusal side effects used by retry selection. | `the_label_index_changes_no_run`, `scoped_parent_guard_rechecks_after_child_growth`, `a_restore_drops_the_not_blocked_memo`. Open for all reachable mutation sequences. Parity with a faulty scan preserves the fault. |
| W6. Retry and publication | `probe_with_fallback` rebuilds after a stall with refusals. At each guarded probe, including shared ABox, derived equality and realization, `weaker_guards` drops the more frequent of path and parent refusals first (parent on ties), preserving the independent guard. If the kept one then refuses too, the next attempt swaps the two, unless only one had refused at first, and the one after keeps the joint reader alone. With only joint refusals the retry goes straight to baseline. Each fresh graph gets a new slice capped by the overall deadline. Only the winning attempt supplies proof, validation and trust. | `a_stall_drops_the_guards_in_order`, `no_retry_runs_past_the_hard_deadline` and [the reasoner test](../../crates/owl-dl-reasoner/src/classify.rs) `guarded_retry_candidate_still_needs_block_verification`. A successful retry still owes W1–W5. |
| W7. Depth and exit validation | Check every reachable centre, including when no final block remains. A body spanning multiple hops can distinguish equal pairs. Either carry its outstanding obligations through the boundary or check the larger context. | `a_deep_body_makes_any_block_unvalidatable`, `a_violation_is_found_beside_a_nominal` and `a_check_out_of_budget_is_truncated_not_valid`. `preserves_guarded_paths` compares indexed linear paths. `gp4a_matches_hermit` and `d2_matches_hermit` pass. General branching bodies remain open. |

### What the signals establish

- `unencoded_chain_block_sats` counts main-tableau satisfiable exits exposed
  to unencoded chain blocking. A discarded branch can contribute. A zero
  count says nothing about wedge exits.
- `RUSTDL_WEDGE_BLOCK_VALIDATE=1` enables a diagnostic. An invalid proposed
  model can coexist with a different genuine model. An unsupported shape
  (`unvalidatable`) or exhausted budget (`truncated`) leaves the question open.
  A validated exit addresses the local checks that ran. For the separate
  class recheck see [wedge trust](../known-limitations/wedge-trusted-sat-not-validated.md).
- The default check (#896, since 0.9.0; `RUSTDL_WEDGE_DISTRUST_INVALID=0` turns it off) acts on
  the *invalid* verdict.
  See [below](#not-using-an-invalid-model).
- A consistency recheck targeting non-equality blocks can miss equality
  blocks. Inspect `relies_on_trusted_consistency` on `consistent`.
  On `classify`, `incomplete: false` alone does not establish
  `completeness_guaranteed: true`. The latter concerns the hierarchy.

### Not using an invalid model

Before 0.9.0, and with `RUSTDL_WEDGE_DISTRUST_INVALID=0`, a wedge `Sat` counts as evidence even
when its graph is not a model. In #896 this lost `C10 ⊑ C0` with `incomplete: false`. Now an
*invalid* `Sat` is dropped wherever it would be used. Nothing is concluded from the
failed check itself, so no subsumption or empty class can come from it.

First the wedge searches once more (`RUSTDL_WEDGE_INVALID_REPAIR=0` skips this). At each
finished branch it runs the same check, lets only an equal pair block the nodes at fault
(equal labels, equal parents, equal roles between them), and goes on with the work those
blocks held back. Refusing a block removes no model, so an `Unsat` from there is as sound
as any other. A `Sat` is used only if its graph passes the whole check and the clauses
state the whole ontology. Every other outcome (a cut, a graph still invalid or not judged)
is thrown away, and the first, invalid one goes to the table below. The repair is given up
at 16 rounds and nodes, or after 64 times the clause matches of the first search (of 1,000
if it made fewer), and not begun where more than 16 nodes are at fault. A class whose own model is invalid but
that labels a node of a model repaired earlier in the run takes that node's labels: every
clause was matched there. `wedge_block_validation.repaired` counts both.

The check reads clauses, so a graph that passes it is a model of the clauses. The main
tableau can still know better where clausification left something out.
`owl_dl_core::clause_coverage::gaps` decides that for the ontology: no repaired `Sat` is
used, and no labels are kept or taken, if it finds any of

- a clause deferred by the clausifier or refused by the matcher, or a complex member of a
  disjointness left out by the first of two runs (#613);
- a data range on a property that some axiom asks a value of, directly or through its sub-
  and superproperties. The wedge reads a range as a class name: it does not count its
  values, split it, or see that disjoint properties share one;
- a nominal in the TBox or RBox. Without one, no node stands for an individual, and the
  graph can be put beside any model of the ABox, whose facts the wedge may not have;
- a reflexive role, the universal role, a counting restriction on a non-simple role, a
  chain or transitive role that was not encoded, a functional role without its `≤1` clause;
- a role hierarchy that the engine ignores for its size, or `RUSTDL_TAUTOLOGY_SKIP`;
- for the consistency wedge also a negative property assertion.

The list is an allow-list in code: it matches every kind of axiom and class expression, so
a new kind must be judged before it compiles. It does not include what conversion dropped,
which no engine sees and `dropped` reports.

| Evidence | With an invalid model | If that is cut |
|---|---|---|
| Labels of a class (prune its pairs) and its satisfiability | The main tableau decides the class. Its own model then replaces the labels where `main_tableau_sat_is_model` holds. Otherwise each pair is tested, at most 256 different ones outside the old labels | `incomplete` |
| Countermodel of a pair | The main tableau decides the pair | `incomplete` |
| Snapshot replay (`RUSTDL_SNAPSHOT_CAPTURE=1`) | Its graph is never checked, so replay is skipped, its positive answers too | normal pair test |
| `a ≠ b` probe for a derived equality | The pair is undecided, not refuted | `derived_same_undecided` |
| Consistency (`consistent`, `classify`, the queries) | The main tableau decides, as in #661 | `incomplete`, `consistency_undetermined`, or undetermined |
| `realize`'s witness model | No pruning, each type is tested | as for any type test |

The base model that class probes reuse on an ABox (D′) needs no check: only an `Unsat`
reached from it is used.

The limits on retries are soft. A retry is charged when it ends without a verdict. After
four of those for a class, or 20 s of them in the run, the remaining ones are recorded
as cut without being tried. Retries that decide are free, those already running on other
threads still finish within their own budgets, and one slow failure can pass 20 s by
itself. They hold with no time limit too (`--pair-timeout-ms 0` and no global one), where only the
limit of 256 pairs falls away: one retry can take hours. `RUSTDL_MAX_NODES` and the depth limit
can also cut a retry. That is reported too, whatever `RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE` says.

`realize`, `diagnose` and `report` classify with a longer limit per pair than `classify`, or with
none. There one limit of 20 s holds for the whole command, and everything the check adds counts:
second searches and retries, also those that decide (`check_limit.rs`). Past it an invalid model is
neither repaired nor retried. With several threads the sum can be 20 s per thread. `diagnose` and
`report` name these cuts and are `incomplete`. In `realize` they can only affect the direct types:
each type of an individual is probed itself, and the direct ones are checked again
(`direct_types_unverified`).

**Beside a nominal.** Let $G$ be the graph and $b$ its choice of blockers. The unravelling
$U(G, b)$ is fixed by these two alone, so a clause that fails in it shows that it is no model,
whatever else is not checked. The node of an individual is one element, and $U(G, b)$ repeats
only what hangs in the tree below it. Four things differ from a forest.

1. *Merged nodes.* All reads go to the survivor, which has the labels, edges and children of
   both. In such a pool the search takes no merged node as blocker, and the check follows it.
2. *Which nodes are blocked.* The search refuses more blockers here (a parent or a blocker
   that carries a nominal, a counted witness). The check uses the same refusals. Otherwise it
   would replace a node that was expanded, and judge an interpretation nobody proposed. One
   refusal is left out, with or without nominals: `blocker_ro` does not ask `owes_its_parent`.
   A node that the search expanded only for that reason can be read as a copy.
3. *A copy next to an individual.* If $m$ has an edge to the individual $o$, each copy of $m$
   has one too. That adds neighbours to $o$ with the labels of $m$. An existing binding stays,
   a class at $o$ stays absent, an $\exists$ or $\forall$ sees no new kind of neighbour and a
   maximum is only exceeded further. A minimum of two or more could be met by copies alone,
   which the check does not see.
4. *Edges outside the tree.* An individual can have a neighbour that is itself blocked or
   hangs below a blocked node. The graph holds it, $U(G, b)$ does not. A failure that binds
   one is not counted. A blocked node with an edge outside the tree is not read as a copy in
   rules (A) and (B), so an exit with one is not validated. Where the copy of such a node could
   meet the head of a clause at its parent, rule (A) reports no failure
   (`a_head_met_by_a_copy_that_is_left_out_is_no_violation`).

What copies add to an individual (3, a maximum exceeded only by them) is not looked for, so
an exit with a block is `validated` in no such pool. A graph without a block is its own
unravelling, is checked in full and can be `validated`. Some such exits were `unvalidatable` in
0.9.0: the check did not know the refusals in 2, so it saw blocks that the search had refused, or
ran out of steps looking for them.

A deep body is different: around a block it cannot be matched on the graph at all, so by default
an exit with a block stays unjudged as a whole where the pool has one. `RUSTDL_WEDGE_DEEP_BODIES=1`
judges it ([below](#deep-bodies-judged-on-the-unravelling-892-opt-in)).

So an `invalid` is meant to be a clause that fails in the unravelling, but there are three
exceptions: the minimum in 3, a node read as a copy because of the refusal left out in 2, and rule
(B), which reads the blocked children of a blocker with their own labels, so that it does not see
a head met only by one of their copies. Nothing rests on that, though. An `invalid` verdict is never a premise, on any path in the table above:
the graph is only dropped. What replaces it is an `Unsat` of a search that refused some blocks
(sound, since a refusal only creates work), a graph that is `validated` (impossible here with a
block), or the main tableau's own verdict. So a false `invalid` cannot make a wrong subsumption, an
empty class or an inconsistency. It can cost time, and where the retry is cut the pair stays
without a proof, as before, but now with `incomplete` (or an undetermined `consistent`). In a run
that its global time limit stops, that extra time can also cost other answers.

Prunes on the main tableau's replacement model are not trusted wedge refutations, so
`trusted_sat_refutations` does not count them. `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`
still verifies them.

An *unvalidatable* `Sat` stays trusted. It does not set `incomplete`, because most such
exits are right. `wedge_block_validation.unvalidatable` counts them and
`wedge_block_validation.distrusted` says how many classes and pairs were dropped and
how many of these stayed undecided.

**What the clauses leave out (`RUSTDL_WEDGE_DISTRUST_GAPS=1` to `=3`, default off).** A graph that
passes the check, or that the check cannot judge, still says nothing about an axiom that
is not in the clauses. With this flag (it needs the default check) `classify`
and the subsumption queries treat a `Sat` whose graph touches one of the gaps listed above
like an invalid one: the main tableau decides, and a cut is `incomplete`.
`wedge_block_validation.uncovered` counts these exits. `GapCheck` in the same module says
which gaps a graph touches. Let $M$ be the graph's unravelling, with a class true at a node
exactly if it is a label there.

- *Deferred axioms*: evaluated on the labels, with "may hold" and "must hold" kept apart.
  The gap is harmless if the axiom must hold at every node. Unravelling only repeats the
  labels of nodes, so it then holds in $M$.
- *Data ranges*: touched if the graph has an edge of a property that some axiom asks
  a value of, or if a range is used outside a restriction. The clauses have no
  cardinality of data values at all, so an axiom with one is evaluated like a deferred one.
- *Nominals* (from `=2` on): touched if a node carries one. Without one, $M$ can be put beside any model
  of the ontology, since every axiom but those of the next point is about one connected part.
- *Everything else in the list* is touched by every graph, except the universal role:
  the main tableau does not know it either, so nothing would be gained by asking it.

A nominal in a large ABox touches the model of nearly every class, and nearly all those
models are right. So all retries for gaps in one run together get 2 s
(`RUSTDL_WEDGE_DISTRUST_GAPS_MS`), those that decide included. After that the models are
used as without the flag, and each class and pair not asked about is recorded as cut
(`incomplete`). This limit, too, holds in a run without a time limit.

At `=3` a graph that the block check could not judge is treated the same way. What is left
in `classify` without a sign then needs a graph that passed the check, a wrong argument
above, or a fault elsewhere: in the consistency wedge or in the main tableau.

`=any` treats every gap as touched. It exists to measure what telling them apart is worth.
The consistency wedge is not covered; `relies_on_trusted_consistency` reports that one.

**`=2`: the unravelled model too.** #892's two inputs lose an empty class behind an
unvalidatable exit. With `RUSTDL_WEDGE_DISTRUST_INVALID=2`, where the block check has no
answer, [`unravel.rs`](../../crates/owl-dl-tableau/src/hyper/unravel.rs) matches every
clause on the unravelled tree to the depth the clause reads. It needs no star shape, so
it covers W7's branching bodies for pools without nominals on tree-shaped graphs, and it
finds both. A graph with an edge outside the tree, a pool with nominals, a clause without
a match plan and an exhausted budget remain open. So in practice the consistency wedge's
exits with a block are still unvalidatable. The walk matches role atoms with the role
hierarchy, so it is skipped where the classify wedge runs without it
(`wedge_hierarchy_blind`), and the block check's own verdict stands.

This level is expensive on some inputs. A subset block hides witnesses nested under the
blocked node, so an ordinary $A \sqcap \exists r.(B \sqcap \exists s.C) \sqsubseteq D$ is broken
in the unravelling even where no answer is lost. On `galen` nearly every exit fails this
way, and asking the main tableau instead took over 190 CPU-s against 8. A cheap version
would have to repair the graph: refuse the blocks used by the broken clause and resume
the search.

**Known misses that remain.** All have an unvalidatable exit and no sign but that count.
The figures are of 2026-12-27, before the check read pools with nominals, and were not renewed:
`=1` now misses fewer. An independent review ran 480 small mutations of the four test frames (role hierarchy,
inverses, nominals, symmetry, chains, ABox) against HermiT. Files with a miss: 310 with
the flag off, 245 at `=1`, 58 at `=2`, with no false positive at any level. Every one of
the 58 names an individual (`ObjectOneOf`), and without those axioms `=2` misses none of
them: the walk gives no answer for a pool with nominals. Three of the 58 are inconsistent
ontologies reported consistent (15 at `=1` and with the flag off). On 4,500 random
ontologies without nominals 115, 6 and 1 files have a miss. The last one's graph has an
edge outside the tree. These are stress inputs, not an estimate for real ontologies.

The main tableau is the fallback, so its own open obligations (M1 to M5) apply to the
answers it gives here.

## Worked examples and controls

These are hand derivations from the committed
[wedge inputs](../../crates/owl-dl-cli/tests/fixtures/wedge_block_validation).
At the audited commit, the CLI with validation enabled and a 1,000 ms
classification pair budget agrees with the HermiT expectations in
[the active suite](../../crates/owl-dl-cli/tests/wedge_block_validation_cli.rs).

| Input | Semantic consequence | Observed answer |
|---|---|---|
| `im1`, `d2` | A, G, P and Q are empty | All four reported empty |
| `gp4a`, reordered `gp4b` | Q is empty | Q reported empty |
| `gp4_abox` | Inconsistent | `consistent: false`, no trusted consistency |
| `gp4_ctl`, `gp4_abox_ctl` | Q can be inhabited | No empty class, respectively consistent |

The ABox control still has one unvalidatable exit and relies on trusted
consistency. The positive case has no satisfiable exit to validate.

**W1 and W7.** In both `im1` and `d2`, any A has a W-successor in D1 or D2.
Either alternative entails B at the A node. A G requires a Z-successor P
with a U-successor A, hence B. In `d2` this exact two-edge pattern is
forbidden at G. In `im1` the B successor instead imposes at most one
R-successor on P via inverse U. P has an R1-successor E and its incoming
Z from G gives it an inverse-Z successor G. Both roles imply R. Disjointness
of E and G forces distinct successors, contradicting the maximum.
Thus G is empty in either case. Propagate emptiness through the required
successors of A, P and Q in turn. This also supplies a check independent
of a proposed blocking repair.

**W7 solved example under pair equality.** In `gp4a`, Q requires a G1-and-G2 witness.
G1 forces three T steps through M and N to D1 or D2. Both outcomes are
forbidden at the starting witness. Q is therefore empty, and asserting
Q(a) makes the ABox inconsistent. In the control the witness needs only
G1. Interpret G2 as empty and use a D1 endpoint for both required paths.
The H branch permits the same M and N labels in a different context.
Equating the final pair cannot communicate the earlier prohibition. The path guard checks the earlier ancestor labels before permitting reuse, so the G1-only context cannot stand in for the one requiring both labels.

**W2 positive regression.** In `joint_le`, every P needs disjoint A1 and A2
successors via U, both necessarily B by the W alternatives. A G needs a
T-predecessor P and imposes at most one U-successor in B there. Neither
copy alone exceeds the bound. Together they rule out G, hence B and
both A classes, then P and Q. The current default finds all six and
`joint_le_ctl` returns no empty class.

**M4 under a forced cap.** In
[`n02_tail4_right`](../../crates/owl-dl-cli/tests/fixtures/tableau_parent_eq/n02_tail4_right.ofn),
each W requires an a-edge to P followed by four r-edges to Z. The inclusions
compose that path to t4, whose universal at W forces D at the endpoint.
D and Z are disjoint. Thus W, C, Y, P and Q are empty. The CLI test checks
P and Q. At defaults both are unsatisfiable. With
`RUSTDL_NONSIMPLE_MAX_STATES=1` both return `sat` with a warning.
This distinguishes a signalled fallback miss from a default answer.

### A replacement blocker that expires during replay (#876)

[The 12 axioms](../../crates/owl-dl-cli/tests/fixtures/wedge_block_validation/876_late_maximum.ofn)
violate W4 on `3451e2cc`. Assume C. In the traced run its S0, S1 and Sq
successors are P nodes 1, 2 and 3. Their U children are 5, 7 and 9.
Initially 5 blocks both 7 and 9. Two witness steps through W0 and W1
deliver A2 to 5, forcing at most one R successor on 1.

On replay 9 loses 5 as a blocker but can still use 7. Neither 2 nor 3
has the maximum yet. Then 7 expands and delivers the maximum to 2.
Now neither candidate can block 9. The nominal-free drain discarded
the skipped generation at 9, so it exited with A0 there and no W0
witness. The read-only label comparison also missed the difference
between the parents' maxima (W7). Removing S1 removes the temporary
replacement.

The default incremental re-seed now records skipped generations on
edges that can deliver a class or maximum to the parent while that guard is active.
It rechecks them at a candidate Sat leaf, after open choices close. Expanding 9 forces the same maximum
on 3. Since Sq is a subproperty of inverse R, both the root and a D
witness are R successors of 3. Identifying them contradicts C disjoint
from D. Without disjointness the merge is legal. The test
`late_maximum_invalidates_the_replacement_blocker` checks both outcomes.
This does not establish W4 for arbitrary generators or strengthen the
read-only validator.

In `877_label.ofn` the late consequence is a class L forbidden at the
Sq successor. On the original #877 branch the read-only validator also
failed to flag this case. The new index checks every head of one-edge
rules in both orientations, including signed subroles. Rechecking a skip
does not consume another #808 scan. The attempt has a separate limit of
16,384 rechecks across passes and backtracking. Exhaustion stalls the
attempt. If a weaker retry returns Sat, classification reports incomplete.
Ordinary generation still pays the original scan cost. Rechecks restore
both the #808 failed scans and the #868 parent-driven subset. The
nominal path retains its existing re-fire schedule.

### Positive returns and finite branching (#876)

In `other_all_1_2.ofn` the rule U(x,y) ∧ A2(y) ∧ R(x,z) → Z(z)
has two arms. The U child of the Sq successor can be blocked by the
U child of the S0 successor. Both parents have label P. Only Sq makes
the root an R successor, so copying A2 requires Z on the C root.
The original joint check (W2) only indexed denials here. It now also
checks rules with two or more arms whenever at least one head atom
can affect a node other than the trigger. Rechecking an
unchanged predicate alone cannot detect this difference.

In `main_scan_limit.ofn` both W0 alternatives imply A1. Seven older
parents create independent choices before the Sq successor forces the
C root to coincide with a D witness. On 45afdebd the 128th failed scan
stopped the guarded attempt at branch 256. With 300 unrelated axioms
the proof finished after 254 scans and 510 branches. In nominal-free
pools, give priority to a generator whose edge can trigger a maximum
counting the predecessor, including qualified bounds and bounds
greater than one. Repeating generators stay deferred. The original
limits still apply, and a different finite proof may still be cut off.

The corresponding controls remove Sq ⊑ R⁻. Both then admit C.

The review of #880 found a time trade-off on `880_po00707_1000ms.ofn`.
With the new order, classification found five of seven empty classes
at 1,000 ms per pair and reported `incomplete`. At 10 seconds per pair
it found all seven. Timing depends on the machine and load.

### One extra edge on a joint rule (#876)

The two P parents can have identical labels while only the Sq parent
has an R edge back to the root. A U child blocked by its S0 counterpart
can then omit a witness that matters only on the Sq side.

- In `880_miss_a_deep`, the U child's WA0 witness supplies DA0. The rule
  forces Z at the C root. Testing the U child's labels cannot establish
  that it already has the required witness.
- In `880_miss_a_hop`, that witness delivers A1 to the U child. The rule
  follows R to the root and H to its HF successor, which must also be Z.

For these filter-free two-arm trees with one extra edge and a single
class conclusion, index the arm opposite the conclusion. In these two rules a direct edge from the rule root
reads the incoming edge in the parent comparison. This guard can require expansion but never asserts a class.
The controls remove Sq ⊑ R⁻ and admit C. The next section
extends this check to longer paths.

### When the clause starts at the return target (#876, review of #881)

All four cases violate W2. W7's linear path guard only indexes denials,
so it cannot repair these positive rules. In the C probe the Sq and S0
successors carry P. Each needs a U child in A0, which requires a W0
witness in DA0. On the reviewed build only the S0 child gets that
witness and the resulting A1. The Sq child uses it as a blocker. The
missing fact that matters is the **local W0 witness**, even if A1 were
already present. Only the Sq parent has an R edge back to C.

| Fixture | Block in the trace (child/parent ← blocker/parent) | Consequence of expanding the child |
|---|---|---|
| `881_miss_rule_from_target` | 4/2 ← 3/1 | The clause starts at C. R⁻ leads to P, then U and W0 to DA0. This forces Z at C. Sq reaches R⁻ through Sr. |
| `881_miss_two_heads` | 4/2 ← 3/1 | The nested U premise forces Z or Z2 at every R successor. C excludes both. |
| `881_miss_root_label` | 4/2 ← 3/1 | DA0 implies M and the R successor is in T. Together these force L on P, then Z at C. |
| `881_miss_hop` | 5/3 ← 4/2 | Both arms continue. Following R then H forces Z at node 1, which is already in HF. |

The old nested index required exactly three edges, two arms starting at
the clause root and one class head on the opposite arm. Instead, cut
each potential trigger edge in a filter-free tree. For a positive rule,
index the signed role in each orientation with a class premise on the
child side, a possible effect on the other side and an adjacent context
edge at the centre. The two sides are the directed subtree and its
complement, which includes X. Orient the context edges outwards too.
Check classes at their actual variables. Denials are not extended in
this way. Branching ones keep the outgoing trigger check. Linear ones
have no joint reader, only the path index, which does not cover them all
(see [what is still missed](#still-missed-silently)).

With distinct parents, refuse reuse if the centre tests hold, the child
can still supply a missing class or continuation, and the incoming edge
and predecessor classes match here but not at the peer. This is a local
necessary-context check. It never follows the continuation or asserts
the conclusion. It retains the old star and three-edge refusals and
uses the same base, query, cache and retry paths. The four
`nested_return_*` CLI tests also remove the Sq role link. With that link
absent R can be empty, so C can be inhabited.

### When the clause starts at the witness (#876, review of #886)

In `leaf1`, A1(y) ∧ U⁻(y,p) ∧ R(p,z) → Z(z) has the same meaning as
the rule in `same1`, written with U(p,y). On 9c95dd93 only the latter
refused the block of 4 by 3 (parents 2 and 1). In `leaf2` the same
block suppresses DA0 at the W0 witness, where the clause starts with
W0⁻ followed by U⁻. In both, cutting U puts X on the child side.
The guard now recognises this orientation. It ignores the cut edge
itself when checking for a continuation at the child and for a return
at the centre. Removing Sq ⊑ R⁻ permits C in both controls.

**Same role, different targets (W2).** In `rec_min`, P requires a U
child in A0. Its W0 witness in DA0 forces A1 and hence M on the child.
The rule R⁻(x,p) ∧ U(p,y) ∧ A1(y) ∧ M(y) → Z(x) forces Z at every
Sq predecessor of P. Thus C is empty. DA0 requires C, A0 requires DA0
and P requires A0, so all four are empty. Only C was reported.

In the DA0 probe, node 0 creates C at 1 and P at 2. Node 1 creates
another P at 3. Child 5 of 3 uses child 4 of 2. Both returns match Sq,
but Z at 0 is harmless and Z at 1 clashes with C. The guard now also
refuses when a class head at the actual predecessor is missing and its
labels are not included in the template predecessor's labels. This
conservative comparison needs no prediction of when Z will arrive.
It neither verifies all target constraints nor compares all successors.
Without the role inclusion, R can be empty in the recursive control.

**Choices at the blocked child (W2).** `leaf_choice` is `leaf1` with
Z ⊔ Z2 at the return target. Once its W0 witness gives the U child A1,
the child holds every class the rule tests there, and the guard used to
accept the block again. A rule with at most one head has then fired. A
choice has not: `find_open_disjunction` skips blocked nodes, and the
rule is rooted at the child. The guard now keeps refusing when the head
has several atoms. The refusal still ends once a peer has the same labels
and return context, so it adds no unbounded expansion.

#### Coverage of effects beyond a blocked copy

| Lowered shape | Guard and evidence | Limit |
|---|---|---|
| One edge returning a class, class choice or maximum | `may_deliver_parent_label`, `missing_parent_constraint`, delivery-edge replay, `877_label`, `876_late_maximum` | Selected direct obligations only. Replay cannot correct a still-legal block. |
| Existential or minimum forced onto a predecessor by a maximum | `hides_a_forced_witness`, `cx2` | Selected unqualified maxima of one. |
| Several witnesses jointly exceeding a bound | `joint_reader`, `joint_le` | Selected qualified maxima of one. A rule delivering a larger maximum differs from counting its witnesses. |
| Guarded linear denial | `preserves_guarded_paths`, `gp4a`, `d2` | Requires a class guard at X, an indexed path from X down to the blocked child with exactly the generating roles (no subroles), and different parents of the two copies. |
| Star or nested branching denial, positive tree with a class, disjunction, maximum or generator head | `joint_reader`, `joint_cl`, `880_miss_a_ex`, `nested_return_indexes_effects_outside_the_trigger_subtree` and the four cases above | Requires a class premise on the trigger side and a distinguishing adjacent predecessor context. Positive triggers can point either way (`leaf1`, `leaf2`). For direct class heads compare target labels too (`rec_min`). Linear denials have no joint reader, to avoid scanning inactive guards (#836). The path index covers only those in the row above. |

#### Deep bodies judged on the unravelling (#892, opt-in)

With `RUSTDL_WEDGE_DEEP_BODIES=1` an exit beside a body of two or more steps is judged on the
unravelling itself (`hyper/unravel.rs`), when the check on the graph does not pass it. Every clause is
matched there, to the depth that it needs. An individual is one element. So is one end of an edge
that a merge or a role chain left outside the tree. What is copied next to such an element occurs an
unknown number of times, and every doubt counts against the graph: two of the copies never count as
the same one, and a maximum that meets a copy fails.

Most graphs fail this check: a label that the search would have added one step further down is hidden
by the block. On galen 243 of 282 do, and taking the blocks away expands them one step at a time, for
minutes. So the graph is completed (`hyper/unravel/complete.rs`). Where a class, or a successor, would
meet the head of the clause that fails, it is added, the search goes on, and the whole check runs
again.

*Why this is sound.* The added label is a guess and carries no dependencies. So a clash that follows
proves nothing, and the graph goes back to what it was, which was no model. After a `Sat`, every clause
is checked at every element of the unravelling. If all hold, it is a model of the clauses, wherever its
labels came from. A class that its root lacks is not implied. A class that the root has need not be
implied either, so the one place that reads labels as proven (`backfold_derived`) skips such a graph.

A graph that cannot be completed is invalid and takes the way of any other: a second search without the
blocks at fault, here also those between equal pairs, and then the main tableau. In the consistency
check, which goes over all individuals, a graph whose completion runs out of time counts as not judged.

*What stays unjudged:* a graph that is too large to walk, two nodes with the same nominal, an edge that
fits no reading, a clause without a match plan. These models are still trusted. They are counted in
`wedge_block_validation.deep_unjudged`, and the result is not `incomplete`.

#### Still missed silently

By default, with `incomplete: false`, an empty class can still be missed for these
rules (with `RUSTDL_WEDGE_DEEP_BODIES=1` the final graph is checked, whichever blocker the search took),
where P is the compared parent, U its blocked child and R leads
from P back to the return target:

- **Generators and maxima at the return target.** Heads that are
  `Exists`, `AtLeast` or `AtMost` there. When both copies have a matching
  return edge, only class heads are compared with the target's labels.
- **Any head one hop further**, past the return target, in the same case.
- **Denials that start at the witness**, linear or branching, such as
  A1(y) ∧ U⁻(y,p) ∧ R(p,z) ∧ F(z) → ⊥.
- **Linear denials that start at the return target**, such as
  F(z) ∧ R⁻(z,p) ∧ U(p,y) ∧ A1(y) → ⊥. The path index compares the
  exact generating roles. With an Sq edge and Sq ⊑ R⁻ it finds no path.
  Written with Sq itself the denial is covered.

Two remaining W2/W7 gaps in the #886 review sample (counts supplied by the reviewer):

- **Premise three or more edges down** (`deep3`, 392 misses). The U veto moves the block to W0 (6 by 5), hiding W1. A depth-d path guard would need up to d−1 ancestor steps per matching prefix, including the return context, and rechecks after ancestor changes.
- **Role-only premise** (`role2`, 283 misses). U/W0 ending in owl:Thing has no class test. Indexing the required continuation role would add a lookup per candidate and potentially a scan of outgoing edges to check existence. Blindly expanding every such arm risks duplicating recursive trees.

Also open are joins with filters, arbitrary derived
edges, effects confined to the trigger subtree that escape via another
rule, and contexts differing only farther away or at a sibling. Equal
local tests do not imply equal continuations. A possible diagnostic is
to flag trusted Sat exits with a skipped generator on a role marked at
index construction for an unsupported reader. This needs a role set and
one membership check per skip, plus tracking the flag through retries.
It would over-report unreachable rules and would not certify unflagged
models. No such signal or change to `incomplete` is made here.

## Reproduction and review

Run from the repository root with default environment settings.

```sh
cargo test --profile ci-net -p owl-dl-tableau --lib
cargo test --profile ci-net -p owl-dl-reasoner --lib guarded_retry_candidate_still_needs_block_verification
cargo test --profile ci-net -p owl-dl-cli \
  --test tableau_parent_eq_cli --test nonsimple_regime_cli \
  --test wedge_block_validation_cli --test wedge_consistency_blocks_cli \
  --test wedge_refire_all_cli --test wedge_recheck_cli
```

All five former sentinels run in the active suite above. To inspect the
answers and trust fields directly, run

```sh
fixtures=crates/owl-dl-cli/tests/fixtures/wedge_block_validation
for case in im1 d2 gp4a gp4b gp4_ctl; do
  RUSTDL_WEDGE_BLOCK_VALIDATE=1 target/ci-net/rustdl classify "$fixtures/$case.ofn" --json --pair-timeout-ms 1000
done
RUSTDL_WEDGE_BLOCK_VALIDATE=1 target/ci-net/rustdl consistent "$fixtures/gp4_abox.ofn" --json
```

For each change to blocking, identify the affected IDs and the first rule
that can distinguish the copy. Give a failing input and a satisfiable control,
then show that the intended route ran. Check the answer as well as the trust
fields, and repeat after a merge or rollback when the guard reads mutable
state. When a sentinel starts passing, move it into the active suite with its
control. Keep the general obligation open until its assumptions have been
proved or enforced on every applicable exit.
