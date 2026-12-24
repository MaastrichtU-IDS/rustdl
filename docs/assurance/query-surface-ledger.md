# Query-surface ledger: unknown versus negative

Work package A2 of the correctness assurance programme (#363). The
[completeness guarantee ledger](completeness-guarantee-ledger.md) covers
`classify`. This one covers every other query surface and asks one question:
**when a probe reaches no verdict, does the caller find out?**

Checked against `main` at `0bbe276c` (31 October 2026); the `consistent` trust row
(#392) against `83853936`, the #369 consistency rows against `47c28f32`, and the
#369 follow-up against `997a1334`
(both 2 November 2026).

## The rule

A probe that reaches no verdict (a deadline, the live-node cap
`RUSTDL_MAX_NODES`, the search-depth bail-out, a verification that gives up) is
answered in its **sound direction**: "satisfiable", "not subsumed", "not an
instance", "not disjoint", "consistent". That is never a false positive. But it
is not a verdict either, so the caller must be told. #363: *unknown answers must
not be silently reported as non-entailment, satisfiability or consistency.*

No surface in the #363 audit turned a give-up into a definite **positive**.
#396 found two that did, both now fixed:
- `repair` accepted a candidate whose verification probe gave up, i.e. a removal
  never shown to break the entailment;
- the data-property guard of `justify subdata-property` / `disjoint-data-property`
  read its own give-up as "consistent" and could report a non-entailed axiom as
  entailed.

## How a give-up is reported

| Surface | Signal | Meaning |
|---|---|---|
| Rust `*_with_stats` | `QueryStats::incomplete` | the verdict is a give-up in its sound direction |
| Rust `*_reporting`, `Realization` | `incomplete` (second tuple element, or a field of the flags struct there, e.g. `ExistentialSuccessorFlags`; `Realization::incomplete()`) | at least one probe was cut |
| CLI single answer (`consistent`, `sat`, `subclass`, `instance`, `explain`, `prove`, `sat-expr`, `subclass-expr`) | prints `unknown`, exits 3, explains on stderr | no verdict |
| CLI list answer (`instances`, `realize`, `instances-expr`) | stderr warning; members printed are sound | members may be missing |
| CLI `--json` | `incomplete` field | as the Rust field |
| Python | `IncompleteQueryWarning`; the return value keeps its sound direction | as the Rust field |

These `incomplete` fields mean "a probe gave up". That differs from classify's
`incomplete`, which means "a class pair or probe was cut" (a deadline, the node cap, the
decision-depth limit, a `NoVerdict` or a tail skip; #574 corrected the older "only a per-pair
deadline fired"; see the completeness ledger and #220/#221). Each surface's field documents its own
meaning.

The plain Rust functions (`is_consistent`, `is_class_satisfiable`,
`is_subclass_of`, `is_instance_of`, `instances_of`) return a bare value and
cannot carry the signal. Their docs say so and point to the reporting form.

## Surfaces

| Surface | Give-up sources | Rust | CLI text | CLI `--json` | Python | Pinned by |
|---|---|---|---|---|---|---|
| `consistent` | fall-through tableau deadline (`RUSTDL_CONSISTENCY_FALLBACK_MS`; wedge route only: with no individual or `RUSTDL_WEDGE_CONSISTENCY=0` the main tableau has no deadline, #497), node cap, abandon (#182); #344 data-counting verification gives up; the tableau's internal limit, `NoVerdict` (#449: stderr names it a likely bug) | `is_consistent_with_stats` → `incomplete` | `unknown`, exit 3 | `incomplete`, exit 3 | `is_consistent` warns | `consistency_data_counting.rs`; CLI `consistent` tests |
| `consistent` trusted wedge `Sat` (#392) | not a give-up: `consistent` rests only on the consistency wedge's `Sat`, which no main-tableau run verified (the wedge missed clashes in #290 and #376). Never set on `inconsistent`, on a main-tableau model, or on a #344-verified `Sat`. Broader than `wedge_clauses_refused` | `QueryStats::relies_on_trusted_consistency` (the #401 flag, same meaning) | stdout `consistent`, exit 0, one stderr note | `relies_on_trusted_consistency`, exit 0; the same stderr note | `is_consistent` warns `TrustedConsistencyWarning` | `consistent_trusted_sat.rs` (reasoner, CLI); `consistency_data_counting.rs`; `test_consistent_trusted_sat.py` |
| `sat` | node cap (`RUSTDL_QUERY_MAX_NODES` on the CLI/Python entry point; early abandon is armed only under a deadline). A `NoVerdict` (the tableau's internal limit: saturation out of iterations, or a depth bail-out with time left) is `unknown`, exit 3, with a "likely a reasoner bug" stderr line (#449; it was exit 1) | `is_class_satisfiable_with_stats` → `incomplete` | `unknown`, exit 3 | no `--json` | `is_class_satisfiable` warns | `query_give_up.rs`; `test_query_give_up.py` |
| `subclass` | node cap (`RUSTDL_QUERY_MAX_NODES`); `NoVerdict`, as for `sat` (#449). Not a give-up: the H4 hypertableau wedge tried first runs under `RUSTDL_QUERY_WEDGE_MS` (default 3000, `0` = unbounded; #457) and a stall falls through to the main tableau, under the node cap above | `is_subclass_of_with_stats` → `incomplete` | `unknown`, exit 3 | no `--json` | `is_subclass_of` warns | same |
| `explain` | node cap; `NoVerdict` (#449); the wedge budget as for `subclass` (#457) | `is_subclass_of_with_stats` | `: unknown — tableau gave up` (`: unknown — the tableau reached an internal limit` for `NoVerdict`), exit 3 | — | — | `query_give_up.rs` |
| `instance` | per-probe deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS`, default 750 ms), node cap, depth bail-out; a depth bail-out, or a budget cut after a depth-cap hit (#510 C), is retried once on the deep path under `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` (default 60 s, `0` = off; #510 2b), whose cut is a budget cut (`InstanceFlags::depth_fallback = Cut`) and whose `NoVerdict` is #449's signal | `is_instance_of_reporting`; `InstanceFlags::depth_cap_hit` (#510 C) marks a deadline or node-cap cut that had hit the decision-depth limit first, which the retry then takes | `unknown`, exit 3; after a depth-limit hit the warning adds that `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` may help as well as a larger budget (#510 C) | no `--json` | `is_instance_of` warns, with the same clause | `query_give_up.rs`; `test_query_give_up.py`; `depth_cap_hit_flags.rs`, `instance_depth_cut_cli.rs`, `test_depth_cut.py` (#510 C); `instance_depth_fallback_cli.rs`, `instance_depth_fallback_api.rs` (#510 2b) |
| `instances` | per-probe deadline (`RUSTDL_REALIZE_PAIR_TIMEOUT_MS`, default 750 ms), node cap, depth bail-out; never retried (#510 2b) | `instances_of_reporting`; `InstanceFlags::depth_cap_hit` if any probe was so cut (#510 C) | stderr warning, with the same clause (#510 C) | no `--json` | `instances_of` warns (no #510 C clause yet) | same |
| `realize` | per-probe deadline, node cap, depth bail-out (never retried, #510 2b), plus the node cap with the per-probe deadline disabled (`=0`) | `Realization::incomplete()` | stderr warning | `incomplete` | `realize` warns | same |
| `realize` direct types (#388) | the check of two most-specific types the hierarchy left undecided: per-probe deadline, node cap, depth bail-out (or the check is off, `RUSTDL_REALIZE_VERIFY_DIRECT=0`). Not a missing type: a listed type may be a superclass of another. Never set on the saturation fast path | `Realization::direct_types_unverified()` | stderr warning | `direct_types_unverified` | `realize` warns `DirectTypesUnverifiedWarning` | `realize_direct_types.rs`, `realize_direct_types_cap.rs`; `test_direct_types_unverified_warning` |
| `realize` pseudo-model prune (#387) | not a give-up: the prune answered "not a type" from one witness model (no probe), and that witness has a known reason to lack an entailed type: its search chose a disjunct or merge (`branched`), axioms were deferred or refused, or the #137 re-seed net is off (`RUSTDL_RESEED_VERIFY=0` or `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`), or `RUSTDL_INVERSE_FUNC_MAX=0`. `false` means no known reason for loss, not a guarantee (the 2026-11-02 bake-off found no loss in either bucket, so it has no positive control). `witness_prune_active` alone says only that the prune ran. Both are `false` by construction on the realize saturation fast path, on `RUSTDL_PSEUDO_MODEL=0`, and on `instance` / `instances`, which build no witness | `Realization::witness_prune_may_drop()`, `witness_prune_reasons()` | stderr warning naming the reasons | `witness_prune_may_drop`, `witness_prune_reasons` | `realize` warns `WitnessPruneWarning` | `witness_prune_reasons.rs` (CLI), `materialize_realize_flags.rs`; `test_materialize_flags.py` |
| `--saturation-only` (`classify`, `realize`, `subclass`, `instance`, `instances`; #539) | not a give-up: a declared sound under-approximation. No tableau probe runs, so a "no", a missing type, member or subsumption, and an inconsistency the closure does not derive are not signalled by `incomplete`. `classify` is complete on the pure-EL fragment (`completeness_guaranteed`); off it, `consistency_undetermined` is set unless the closure proved the KB inconsistent | `classify_saturation_only` → `ClassificationStats::consistency_undetermined`, `completeness_guaranteed()`; the `*_saturation_only` query functions return no flag (the caller chose the mode) | one stderr note: `realize` and `instances` always, `subclass` / `instance` on a "no", `classify` when `completeness_guaranteed` is false | `realize --json` `saturation_only`; `classify --json` `completeness_guaranteed`, `consistency_undetermined` | `classify(saturation_only=True)`: `consistency_undetermined`, `completeness_guaranteed` | `saturation_only_cli.rs` |
| universal role read as ordinary (#543) | not a give-up (since part 2, only for the uses conversion cannot fold: `∃top.D` with D possibly empty, other `∀`, cardinalities, `Functional(top)`, chain legs, the data top; folded uses state their meaning as built-ins and answer right): the ontology uses `owl:topObjectProperty` (or a property above it, or `owl:topDataProperty` outside the super-property position) where its universal-role semantics could change the answer. rustdl reads it as an ordinary property: positive answers are sound, but a negative answer or a missing entailment may be wrong. Answers, routes and exit codes are unchanged, except `verify-el` (`Verified` becomes `Unresolved`, exit 3, as for a dropped axiom). A proved inconsistency masks the flag on `classify` and `consistent` (and Python `classify` / `is_consistent`) only; the other surfaces error on an inconsistent KB or report the flag as converted. `unlowered`'s `classify_certified` / `realize_certified` stay gate admissions, reported beside the flag. The role-level surfaces (`property-values`, `realize --properties`, Python `object_property_values` and `materialize_inferred_property_assertions`) also flag a property above top, because it relates every pair and they do not list it | `ClassificationStats::universal_role_ordinary` (condition 9 of `completeness_guaranteed`), `CeVerdict` / `CeInstances::universal_role_ordinary`, `owl_dl_reasoner::conversion_report`, `universal_role_ordinary_for_roles` | one stderr note on every command that warns about dropped axioms, plus `justify`, `repair`, `prove`, `diagnose` and `report` (which since #619 also warn about dropped axioms; the `report` HTML shows a banner, unmasked on an inconsistent KB). Since #619 no surface byte-prefilters the file for the flag: a prefix that cuts inside the name hid it (`explain_dropped_cli.rs`). The role-level surfaces include `property-hierarchy`, `disjoint` and `individuals` (#624), and Python's property, hierarchy, property-disjointness and individuals functions (#619); `explain` drops its completeness claim; `verify-el` is unresolved (`UniversalRoleReadAsOrdinary`) | `universal_role_ordinary` on `classify`, `consistent`, `realize`, `disjoint`, `individuals`, `property-values`, `property-hierarchy`, `sat-expr`, `subclass-expr`, `instances-expr`, `justify`, `prove` and `verify-el`; `unlowered` too | `UniversalRoleWarning` from every path-taking function, `classify` via `Classification.universal_role_ordinary`; `rustdl.universal_role_ordinary(path, role_level=False)` | `universal_role_cli.rs`; `top_bottom_roles.rs` (core); `completeness_contract.rs` |
| data range may need a case split (#589) | not a give-up: some data range that is not a single value meets another of its value space without a seeded `⊑` into it (`owl_dl_core::convert::data_case_split_risk`), and no engine reasons by cases over data keys, so a negative answer or a missing entailment may be wrong. Answers, routes and exit codes are unchanged, except `verify-el` (`Verified` becomes `Unresolved`, exit 3, `DataKeyNeedsCaseSplit`). A proved inconsistency masks the flag on `classify` and `consistent` (and Python `classify` / `is_consistent`) only. `unlowered`'s `classify_certified` / `realize_certified` stay gate admissions, reported beside the flag. The key-overlap detector keeps only keys on a data property where a split can matter (#589 D, #648); it is also set for `DisjointDataProperties` over data roles (#645) and an uncounted filter beside a qualified count (#651). It still over-flags | `ClassificationStats::data_case_split_risk` (condition 12), `QueryStats::data_case_split_risk`, `CeVerdict` / `CeInstances::data_case_split_risk`, `owl_dl_reasoner::conversion_flags` | one stderr note beside every universal-role note (every command that warns about dropped axioms, plus `justify`, `repair`, `prove`, `diagnose` and `report`, whose HTML shows a banner); `explain` drops its completeness claim; `verify-el` is unresolved | `data_case_split_risk` beside `universal_role_ordinary` in every JSON result, and in `unlowered` | `DataCaseSplitWarning` beside every `UniversalRoleWarning`, `classify` via `Classification.data_case_split_risk`; `rustdl.data_case_split_risk(path)` (public since #657) | `data_case_split_cli.rs`; `dkey_case_split_signal.rs`; `completeness_contract.rs`; `test_data_case_split.py` |
| `materialize_existential_successors` (#391) | as `realize`; the rows join on ENTAILED types, so `direct_types_unverified` does not apply | `materialize_existential_successors_reporting` → `ExistentialSuccessorFlags::{incomplete, witness_prune_active, witness_prune_may_drop}` | no CLI surface | — | warns `IncompleteQueryWarning` and `WitnessPruneWarning` | `materialize_realize_flags.rs`, `materialize_realize_flags_cap.rs`; `test_materialize_flags.py` |
| Python `materialize_inferred_class_assertions` (#391) | as `realize` (most-specific types) | — (Python only, over `realize`) | no CLI surface | — | warns `IncompleteQueryWarning`, `DirectTypesUnverifiedWarning` and `WitnessPruneWarning` | `test_materialize_flags.py` |
| Python `materialize_inferred_subclass_axioms` (#391) | as `classify` | — (Python only, over `classify`) | no CLI surface | — | the same `IncompleteClassificationWarning`s as `classify` | `test_materialize_flags.py` |
| `sat-expr`, `subclass-expr`, `instances-expr` | as `sat` / `subclass` / `instances` (same single-query node cap; `subclass-expr` also takes `subclass`'s wedge budget, #457) | `CeVerdict` / `CeInstances` `incomplete`; separately `completeness_guaranteed` (pure-EL fast path, or for `instances-expr` the realize saturation fast path, nothing cut, and conversion dropped nothing, #540) | `sat-expr`/`subclass-expr`: `unknown`, exit 3; `instances-expr`: stderr warning | `incomplete` (`sat-expr`/`subclass-expr` exit 3), `completeness_guaranteed` | warns | `expr_give_up_cli.rs`; `test_expr_give_up.py` |
| `disjoint` (classes) | per-pair deadline, node cap; not a give-up: classify's guarantee is false (outside pure EL, or a dropped axiom: #579 counts an unresolved `Import` too) | `DisjointClasses::incomplete` | yes | `incomplete`; `dropped` (#579) | warns | `disjoint_nodecap.rs`; `dropped_axiom_signals_cli.rs` |
| `individuals` | per-pair deadline, node cap; for `same_groups` also any extension probe, and (#579) a dropped axiom: the seed is complete only for the converted axioms | `incomplete` (`SameIndividuals` reads `dropped`; `DifferentIndividuals` is a cut flag only) | yes | `incomplete`; `dropped` (#579) | warns (`same_individuals` also on a drop) | individuals tests; `dropped_axiom_gates.rs`, `dropped_axiom_signals_cli.rs`, `test_dropped_signals.py` |
| `instance`, `instances`, `instances-expr`, `individuals`: consistency (#369) | not a give-up: a POSITIVE answer (an instance, a merge, a difference) on a KB whose consistency the lazy check left undetermined (the consistency wedge stalled or was cut; the main-tableau tail `RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL` is off by default). An inconsistency the check witnesses is `Err(Inconsistent)`, exit 1, "ontology is inconsistent". A negative answer never runs the check | `InstanceFlags::consistency_undetermined`; `SameIndividuals` / `DifferentIndividuals` / `CeInstances` `consistency_undetermined()` | answer unchanged, exit 0, one stderr warning | `consistency_undetermined` (`individuals`, `instances-expr`); `instance` / `instances` have no `--json` | `ConsistencyUndeterminedWarning` | `lazy_query_consistency.rs`, `lazy_query_consistency_cli.rs`, `test_lazy_query_consistency.py` |
| `sat-expr`, `subclass-expr`, `materialize_*` (object/data assertions, sub-property axioms), `property-values`, property disjointness: consistency (#369 follow-up) | not a give-up: a POSITIVE answer ("unsatisfiable", "subsumed", or non-empty) on a KB whose consistency the lazy check left undetermined: the wedge stalled or ran past `RUSTDL_QUERY_LAZY_CONSISTENCY_MS` (default 2000; #419's surfaces keep `RUSTDL_CONSISTENCY_FALLBACK_MS`, 10 000). These hold no prepared ontology, so the check runs the wedge straight from the converted ontology (no saturation or full prepare); a tableau-answered expression and `property-values` reuse the one they built. A witnessed inconsistency is `Err(Inconsistent)`, exit 1. No individual: no wedge seed. Since #457 (`RUSTDL_QUERY_NO_SEED_TAIL`, default on) a tableau-answered expression runs the bounded main-tableau tail (`RUSTDL_CONSISTENCY_FALLBACK_MS`, once per prepared ontology): `Err(Inconsistent)` on a proof, flagged when cut. The light route is not checked and not flagged (`docs/known-limitations/tbox-only-inconsistency-light-route.md`) | `CeVerdict::consistency_undetermined()`; `ObjectPropertyValues` / `DataPropertyValues` `consistency_undetermined()`; `materialize_*_reporting` and `disjoint_*_properties_reporting` return `(rows, consistency_undetermined)` | answer unchanged, exit 0, one stderr warning | `consistency_undetermined` (`sat-expr`, `subclass-expr`, `property-values`, `disjoint` for its property half) | `ConsistencyUndeterminedWarning` | `lazy_query_consistency_followup.rs`, `lazy_query_consistency_cli.rs`, `test_lazy_query_consistency.py` |
| `sat`, `subclass`, `explain`, `prove`: consistency (#428) | not a give-up. First the #313 guard, shared with `sat-expr` / `subclass-expr`: the `ABox` saturation (bounded at 3 s in classify's high-work class, unbounded in the low-work class; `RUSTDL_QUERY_GUARD_ABOX_MS` overrides, `0` = unbounded; a cut is no verdict), the EL saturator's `⊤ ⊑ ⊥`, `abox_check` and the reflexive empty clause. A proved inconsistency is `Err(Inconsistent)`, exit 1, "ontology is inconsistent" (on main: the vacuous unsat / yes, or no answer on `family.ofn`). Then, after a POSITIVE answer that is not a tautology ("unsatisfiable" other than `owl:Nothing`; "subsumed" other than `C ⊑ C`, `C ⊑ ⊤`, `⊥ ⊑ C`), the #369 lazy check; an undetermined verdict keeps the answer and flags it. With no individual (#457 residual 2), an answer the main tableau found (the prepared route) runs the bounded main-tableau tail and errors or flags as above (`prove`: `kb_inconsistent`); a told, saturation or H4-query-wedge answer (the light route) is not checked, a documented gap (`docs/known-limitations/tbox-only-inconsistency-light-route.md`). `sat owl:Thing` and `owl:Thing ⊑ owl:Nothing` are the consistency check (#427) and run neither. A lent consistent verdict (justify's subsets) skips the guard. `prove` runs the guard before its step proof and the lazy check after one, and reports an inconsistent KB as entailed, with the inconsistency core as the justification (#456: the minimal inconsistent subset `justify <file> inconsistent` returns, not a minimal set entailing the subsumption); `false` claims nothing. `RUSTDL_CLASS_QUERY_GUARD=0` reverts | `QueryStats::consistency_undetermined`; `ProveFlags::kb_inconsistent` | `sat`/`subclass`/`explain`: answer unchanged, exit 0, one stderr warning; `prove`: a stderr note pointing at `justify <file> inconsistent` | no `--json` (`sat`/`subclass`/`explain`); `prove --json` `kb_inconsistent` | `is_class_satisfiable` / `is_subclass_of` warn `ConsistencyUndeterminedWarning` | `class_query_guard.rs`, `class_query_guard_cli.rs`, `no_seed_tail_457.rs` |
| `property-values` (object) | per-pair deadline, node cap; fragment whitelist; (#579) a dropped axiom | `incomplete` | yes | `incomplete`; `dropped` (#579) | warns (also on a drop) | property-values tests; `dropped_axiom_gates.rs`, `dropped_axiom_signals_cli.rs`, `test_dropped_signals.py` |
| `justify` (incl. `--all`, `--laconic`) | any probe under it: node cap (`RUSTDL_MAX_NODES`), a cut instance probe, the consistency fallback deadline. Top-level probe → no verdict; a QuickXplain subset probe → non-minimal; an enumeration branch probe → a justification may be missing (#396) | `JustifyOutcome { status: Verdict, incomplete }` from the `*_reporting` finders; `minimal_guaranteed` cleared on a QuickXplain give-up | top level: `unknown`, exit 3; otherwise stderr warning | `status: "unknown"` (exit 3), `incomplete`; `enumeration_complete: false` under `--all`. #619: a dropped axiom gives a stderr warning (a justification may be missing, "not entailed" may be wrong), `dropped`, and `enumeration_complete: false` with or without `--all` (`explain_dropped_cli.rs`) | `justify`, `justify_all`, `PreparedOntology.justify*` warn | `justify_give_up.rs` (CLI, reasoner); `test_justify_give_up.py` |
| `repair` | as `justify`, plus each candidate's verification probe | `Repairs::incomplete`; `complete` cleared; a candidate whose verification gave up is dropped and counted in `unverified_gave_up` | top level: `unknown`, exit 3; otherwise stderr warning and a note. #619: with a dropped axiom, a stderr warning (a repair may not break the entailment in the full ontology, or be minimal) and the text claims completeness only "w.r.t. the converted ontology" | no `--json` | `repair` warns | same |
| `diagnose` | classify's unsat probes (node cap: a class reported satisfiable without a verdict); the consistency check on an all-classes-unsatisfiable ontology; the justifications under it as `justify` | `Diagnosis::{incomplete, unsat_probes_cut, consistency_gave_up}` | stderr warning per cause; #619: a dropped axiom gives a stderr warning, and "consistent" / "coherent" say they hold over the converted ontology; `consistent (NOT witnessed …)`; `coherent: no unsatisfiable class found (N check(s) gave up)`; per-entailment `unknown` lines | no `--json` | `diagnose`, `debug` warn | same |
| `report` | everything under it (diagnose, per-root justify and repair) | — (CLI only) | HTML banner, stderr warning; #619: a dropped-axioms and a universal-role banner, and the footer claims repair completeness only w.r.t. the converted ontology | — | — | `report.rs` unit test |
| `prove` | the subsumption check (node cap); the justification fallback, as `justify` | `prove_entailment_rcstr_reporting` → `(ProveEntailmentResult, ProveFlags)`; `ProveEntailmentResult::Unknown` | `unknown`, exit 3; fallback give-up: stderr warning; #619: a dropped axiom gives a stderr warning (a proof may be missing, "not entailed" may be wrong) | `entailed: false`, `status: "unknown"`, `incomplete`, exit 3; #619: `dropped` | no binding | `prove_give_up.rs`, `explain_dropped_cli.rs` |

`completeness_guaranteed: true` on the expression queries is only as strong as the
fast-path gate behind it (`is_pure_el`, or for `instances-expr`
`realize_saturation_eligible`). Any recorded gate/engine gap there, such as the
chain-induced poison residual, surfaces as a guaranteed answer, the same exposure
`classify --json` carries; no corpus net covers these surfaces.
Since #540 the guarantee also requires that conversion dropped no axiom (the
probed ontology's own `dropped`, so a drop in the query expression counts too, as
`classify --json`'s condition 7; the stderr warning names that same list), and
`explain` says "closure is complete" only under the same condition; with a drop
its pure-EL "no" reads "closure is NOT complete for the input" (after "pure EL
after dropping axioms it could not convert"). Pinned by
`expr_dropped_axiom_cli.rs` and `completeness_contract.rs`
`a_dropped_axiom_voids_the_expression_query_guarantee`.

An unknown class IRI is not a give-up and gets no verdict on any of these
surfaces: `sat`, `subclass`, `explain`, `instance`, `instances`, `justify` and
`prove` return `ReasonError::UnknownClass` (CLI: `class IRI not in ontology`,
exit 1, which is not the exit 3 of `unknown`). `prove` used to answer "NOT
entailed" instead, even for `Aa ⊑ Aa` (#409).

- **`owl:Thing` / `owl:Nothing` are not unknown (#427).** Every surface above
  resolves them to the built-in ⊤ / ⊥ before the vocabulary, declared or not. A
  declaration interns nothing; it used to intern an axiom-free ordinary class,
  which gave wrong answers such as `sat owl:Nothing` → `sat`. Each argument
  resolves before any shortcut, so a typo beside a built-in is still
  `UnknownClass`. The tautologies (`C ⊑ ⊤`, `⊥ ⊑ C`) are answered without
  reasoning and carry no flag. On `sat`/`subclass`/`explain` the #428 guard runs
  first, so a proved inconsistency still errors, as with `subclass-expr`; `prove`
  answers them before its guard (the proof uses no axiom). `sat ⊤` and `⊤ ⊑ ⊥` are the consistency check, so
  they carry its `incomplete` (a give-up reported as consistent: CLI exit 3 with
  the consistency-budget wording) and its #392 `relies_on_trusted_consistency`
  (CLI: `consistent`'s note). Instance queries of either built-in keep the
  #313/#419 `Inconsistent` error (they take the ordinary instance path on a
  fresh `Q ≡ ⊤` / `Q ≡ ⊥`). `Classification::is_subclass` answers `⊤ ⊑ C`
  `false` (not materialised) unless the ontology is inconsistent, where
  everything holds. `explain owl:Thing owl:Nothing` uses the consistency wording
  and note too. Pinned by
  `builtin_class_queries.rs` (reasoner, CLI) and `test_builtin_classes.py`.

## Not a give-up, but still a gap (filed)

These are not cut probes; they are surfaces that compute less than the
entailments and still report a complete-looking answer. Each needs a decision
about its signal, so each is filed rather than fixed here.

- **disjoint properties, the property hierarchy and data property values** are
  structural. #389 and #390 give them their own signal, `structural_gaps` (CLI
  `--json`, one stderr line in text mode, Python `StructuralGapWarning`), and fix
  the cheap misses (`Symmetric`, disjointness down the hierarchy, `Asymmetric`,
  top/bottom, one-leg chains, anonymous individuals). `incomplete` stays a
  give-up signal. See the
  [completeness ledger](completeness-guarantee-ledger.md#structural-property-surfaces-389-390).
- **other readers of a trusted consistency `Sat` (#429, fixed).** `consistent`
  reports the fact itself (see its row). Since #429 the other readers report it
  under the same name, `relies_on_trusted_consistency`, as a trust decision, not a
  give-up. It is never set beside an inconsistency and changes no verdict.
  - **classify**: the pre-check's wedge `Sat` (`classify_inconsistency_precheck`)
    or the probe's wedge layer (`probe_says_inconsistent`, not counting) sets it.
    The probe's main-tableau layer finding a model clears it. Reported as
    `ClassificationStats` and `classify --json`, one stderr note, and the Python
    `Classification` getter plus `TrustedConsistencyWarning` from `classify`,
    `classify_bytes` and `materialize_inferred_subclass_axioms`. It is condition 8
    of the completeness guarantee, which cannot fail beside PureEl today.
  - **realize** and the `materialize_*` functions over it: copied from that
    classification (`Realization`, `realize --json`, note, warning).
  - **justify** (`--all`, laconic, prepared) and **repair**: set when an oracle
    call answered "not entailed" on a trusted `Sat`, whether the trust came from
    #392's consistency check or #401's lent consistency. On a not-entailed
    result the verdict rests on it; on a justification only its minimality can.
    For repair, a repair may break the query only if the wedge is right.
    `JustifyOutcome` / `Repairs`, `justify --json`, note, warning. Inside justify
    the instance arm takes no trust (`_no_lazy`, nothing lent for `InstanceOf`).
  - **diagnose**: the classification's flag, unless the all-classes-unsatisfiable
    gate's consistency check ran and did not give up, in which case that check
    decides it. `Diagnosis`, note, warning.

  Still not reported: the instance queries outside justify (`InstanceFlags` has
  no trust field) and prove's justification fallback (`ProveFlags`' flag is
  defined on `NotEntailed` only). Pinned by `trusted_consistency_surfaces.rs`,
  `trusted_consistency_cli.rs` and `test_trusted_consistency_surfaces.py`.
- **#369's lazy consistency check: what it does not cover.** All the query
  surfaces above run it after a positive answer. Left out or partial:
  - `materialize_existential_successors` runs `realize`, which already errors
    on classify's wedge pre-check, so a check there would be redundant.
  - `realize --properties` prints a `materialize_*` error as a `# … unavailable`
    comment and continues (the realization above it has already printed); its
    `consistency_undetermined` is not reported. Unchanged by design.
  - An ontology with no individual in an `ABox` assertion (class, object property,
    negative object property, same or different) and no nominal: the wedge needs a
    seed (the gate classify's pre-check and `PreparedOntology` use). On the light
    route nothing is checked or flagged. On the prepared route, since #457, the
    bounded main-tableau tail runs (`RUSTDL_QUERY_NO_SEED_TAIL`, default on): see
    `docs/known-limitations/tbox-only-inconsistency-light-route.md` for the light
    route's gap and why it stays. Individuals that occur only in data property
    assertions or declarations do not count, so `materialize_data_property_assertions`
    and `data_property_values` on such a KB take the same split. A TBox
    inconsistency only the tableau finds is missed on the light route. The gate is also a
    soundness guard: run unseeded, the wedge tests the first class instead
    (`lazy_query_consistency_followup.rs` pins it).
  - With the tail off (`RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL`, default off), an
    inconsistency only the main tableau can find (the wedge stalls) is reported
    as `consistency_undetermined`, not as an error; on the ORE pool the tail ran
    82 times and found none.
  - The wedge's build (one clausify) has no deadline, and its `decide` can run
    past its budget: on `ore_ont_15655` the light check took about 6.6 s (build
    3.4 s, decide 3.2 s against a 2 s budget). Its memory is about 0.5 GB per
    million lowered axioms, so since #428 the light route builds no wedge above
    `RUSTDL_QUERY_LAZY_LIGHT_MAX_AXIOMS` (default 5,000,000; `0` = no limit) and
    the verdict is undetermined. On the ORE pool that skips `ore_ont_1833` and
    `ore_ont_5368` (14.1 M and 18.7 M axioms), where the build took ~7 GB and
    `subclass-expr` (and #428's `subclass`) aborted under an 8 GB limit; nothing
    lies between 4.77 M and 14.1 M. The prepared route (a tableau-answered query)
    still builds the cache inside `PreparedOntology`, as on main.
  - **Not guarded** (#428): `is_class_satisfiable_with_timeout` (`owl-dl-bench
    --timeout`) and `subclass --saturation-only` / `is_subclass_of_saturation_only`.
    L5 does not sample them. The guard's `abox_check` clones its inputs: ~2.3 GB
    extra on `ore_ont_1833`, within an 8 GB limit (as on `sat-expr` before).
  - The light route skips #344's data-counting verification, so a wedge `Sat` on
    a data-counting KB is trusted there (as on main), unlike #419's surfaces.
- **single queries that drop the `ABox` (#401)**: `sat`, `subclass`, `explain`,
  `sat-expr` and `subclass-expr` drop the `ABox` seed when the ontology and the
  query have no nominal and the KB is consistent (`RUSTDL_QUERY_TBOX_ONLY`,
  default on). That is exact by disjoint-union closure of nominal-free SROIQ(D)
  (rustdl has no universal role, the one construct that breaks it: #543 flags its uses with `universal_role_ordinary`, and part 2, implementing it, must gate this route), and dropping
  axioms can never add an entailment. When consistency rests on a trusted wedge
  `Sat` (#392) the answer inherits that trust, so it has its own signal:
  `QueryStats::relies_on_trusted_consistency`, `relies_on_trusted_consistency` in
  `sat-expr`/`subclass-expr --json`, a stderr note in CLI text mode, and Python
  `TrustedConsistencyWarning`. Not folded into `incomplete`. An undetermined
  consistency keeps the seeded path. `prove` reports the same signal on a "NOT
  entailed" (stderr note, `relies_on_trusted_consistency` in `prove --json`).
  Before any of this the old seeded probe runs under `RUSTDL_QUERY_SEEDED_FIRST_MS`
  (default 3000, a wall-clock budget, with the deadline-free search settings), and
  a verdict it reaches is returned as is. So whether an answer carries the trust
  signal depends on whether that probe finished in time: on a slower or loaded host
  the skip may answer instead, with the same answer and the signal set. A sweep
  diff on that field alone is not a regression. Pinned by `query_tbox_only.rs`,
  `query_tbox_only_cli.rs`, `test_query_tbox_only.py`.

## Rule for changes

A change that adds a way for a query to give up, or a new query surface, must in
the same PR add or update its row here, report the give-up on every surface the
query is exposed on (Rust, CLI, Python), and add a test that forces the give-up.
`RUSTDL_MAX_NODES=1` on a small out-of-fragment ontology that generates a
successor is a deterministic way to force one (see `query_give_up.rs`); run it in
its own process, because the cap is cached once per process.

## Node caps

The CLI's `sat`, `subclass`, `explain`, `instance`, `instances`, `sat-expr`,
`subclass-expr`, `instances-expr` and `prove` (around the whole call, so its
justification fallback too, #402), and the Python `is_class_satisfiable`,
`is_subclass_of`, `is_instance_of`, `instances_of` and the three
`class_expression_*` functions, run their one query under
`owl_dl_reasoner::single_query_node_cap()`, which raises the cap to
`RUSTDL_QUERY_MAX_NODES` (default 500000; `0` disables). The list and expression
forms took it in package 2's prerequisite, so a named query and its expression
or list form cannot disagree on the cap. Everything else uses `RUSTDL_MAX_NODES`
(default 50000): library calls, classify, consistency, realize and
`justify`/`repair`/`diagnose` (many probes per query). An explicit `RUSTDL_MAX_NODES` governs both. Both defaults are pinned by
`owl-dl-tableau/tests/node_cap_defaults.rs`, and the scoping by
`owl-dl-reasoner/tests/single_query_node_cap_scope.rs`. The
single-query default was raised from 50000 when the give-up became visible: at
50000, 3 of 43 measurable random ORE ontologies answered `unknown` on `sat` and
`subclass` that finish with a 200k–500k cap.

## Cross-command laws (#363, package 2)

`scripts/cross-command-laws.py` runs the CLI on real ontologies and checks that
commands answering equivalent questions agree. A disagreement between two definite
answers is a bug in one of them; agreement is not proof of correctness. Each operand
is yes / no / unknown, read from the give-up signals in the table above (exit 3,
`unknown`, a give-up flag, an error other than `Inconsistent`, or a 30 s kill). A law
is checked only when every operand it needs is definite; otherwise it is counted as
unresolved, with the reason.

| law | statement |
|---|---|
| L1, L2 | a classify subsumption or equivalence ⇒ `subclass` = yes |
| L3 | a classify-unsatisfiable class ⇒ `sat` = unsat |
| L4 | `classify --json` `consistent: false` ⇒ `consistent` = inconsistent (smoke) |
| L5 | inconsistent KB ⇒ `instance`, `realize`, `disjoint`, `individuals`, `*-expr`, and since #428 `sat` / `subclass` / `explain`, answer yes or error `Inconsistent`, never "no" (`sat`: never "satisfiable"). `sat owl:Thing` is the consistency check (#427) and is not sampled |
| L6 | named and expression surfaces agree (smoke: they differ only by the injected `Q ≡ C`) |
| L7 | a `disjoint` pair (A, B) ⇒ `sat-expr "A and B"` = unsat, and `subclass A B` ≠ yes unless A is unsatisfiable |
| L8 | the `classify --saturation-only` closure ⊆ the classify closure |
| L10 | a realize type C of a ⇒ `instance C a` = yes |
| L11 | `individuals` different (a, b) ⇒ `sat-expr "{a} and {b}"` = unsat |

Ratchets, counted against `crates/owl-dl-cli/tests/fixtures/laws/baseline.json`:

- **R1**: `subclass` says yes where the classify closure lacks the pair.
- **R2**: `sat` says unsat where classify lists the class as satisfiable.
- **R3**: `consistent` says inconsistent while classify says `consistent: true`. A
  `consistency_undetermined: true` from classify does not count.
- **U1** (#363 step 1.5): classify calls a class unsatisfiable that the Konclude oracle (or a
  synthetic spec's hand-checked `known_sat` list, a hard violation) has satisfiable. Never
  exempted for a budget cut. Oracle unsat classes classify misses are listed, not ratcheted.

Not a ratchet, but an oracle check like U1:

- **U1k** (#573): a rustdl surface says the KB is inconsistent (classify `consistent: false`,
  `consistent`, or a per-query `Inconsistent` error when neither of those two says inconsistent). Per-class U1 is
  skipped there, and every surface sharing a false inconsistency agrees with itself, so before
  #573 nothing compared it. The claim is checked against the spec's `known_kb` (a recorded HermiT
  verdict, recorded in `crates/owl-dl-cli/tests/fixtures/laws/known-kb-hermit.tsv`; every
  consistent spec in the quick set has one) or `known_sat`: a contradiction is a
  hard violation, which the cargo gate sees. Otherwise the Konclude oracle: consistent is a U1k
  `discrepancy`; without an oracle the claim is `unverified`. Neither is ratcheted or fails a run
  on its own, because Konclude calls inconsistent KBs consistent (#432, #490); `--hermit` decides
  both (HermiT refutes: a confirmed false inconsistency; undecided: unadjudicated; both fail the
  run). The run prints a `U1k CANDIDATE` line for each one HermiT has not confirmed. Without
  `--hermit`, an unlabelled false inconsistency therefore exits 0 (listed under `unverified` /
  `discrepancies`, not failed). A labelled inconsistent KB that classify calls consistent is
  listed as `inconsistency_missed`, a miss, not a failure.

A pair in the committed Konclude closure is a classify miss. A pair absent from it is a
candidate false positive, which fails a run only if HermiT confirms it (`--hermit`). U1 is
stricter: any U1 discrepancy over the baseline fails the run, and a U1 baseline entry needs a
recorded HermiT verdict, never Konclude alone.

**Before #502 this was weaker than stated.**
- `--hermit` answered "unavailable" for every candidate when `JAVA_HOME` was unset, and on any
  ontology with an unsat class it could not adjudicate an R1 claim at all. Pizza has two.
- Neither failed the run. So an R1 false positive on pizza failed the cargo gate only through
  the `{}` baseline ratchet, and a budget-cut one, which the ratchet exempts, passed silently.

Since #502:
- HermiT is asked per claim (`--consistency=C`, `--supers=C`, `--equivalents=C`);
- `--hermit` without a JVM is an error;
- a HermiT answer that decides nothing is listed under `unadjudicated` and fails the run.

The cargo gate (`cross_command_laws.rs`) still runs without `--hermit`, so a budget-cut R1 false
positive is still not caught there; only a `--hermit` run adjudicates it.

No reported "0 violations / 0 discrepancies" result depended on HermiT. It is consulted only
for a discrepancy, and those runs had none (#502 lists them).

**Coverage.** `--self-test` shows each law can fire on fabricated operands; that checks
the harness, not the engine. Engine-level evidence comes from two places.

Env sabotages (`--sabotage`), each FIRES on the unmutated binary and not in its control:

- R1: `RUSTDL_MAX_CHOICE_POINT=0` + `RUSTDL_MAX_TRIAL_MERGE=0` on `maxmerge_fp.ofn` (#76:
  `subclass A I` says yes, HermiT refutes it). Either flag alone does not restore the FP,
  and on the Stanford pizza both together still give 499 = 499, so `per_pair_fp_gate.rs`
  has no live sabotage; this is #76's live guard;
- R2: `RUSTDL_COMPLEX_QUALIFIER_VERIFY=0` on `complex_qualifier_98.ofn`;
- R3: `RUSTDL_CLASSIFY_INCONSISTENCY=0 RUSTDL_CLASSIFY_CONSISTENCY_PROBE=0` on `family.ofn`. The probe is off too since #446: otherwise a probe give-up (timing-dependent on family) sets `consistency_undetermined`, which R3 exempts.

Source mutants (package F-lite, `scripts/mutants/`): each patch plants one known fault,
built as its own binary and run through the quick mode with `--hermit`. A law catches a
mutant when the mutant's run has a violation, a HermiT-confirmed false positive, or more
discrepancies for an (ontology, law) than the unmutated control under the same env
(`scripts/mutants/detect.py`). Measured 2026-11-02, base 0090dc9f, seed 363:

| mutant | layer | re-opens | caught by | on the curated corpus? |
|---|---|---|---|---|
| M1 | classify consistency pre-check | all named classes unsat read as inconsistency | L4 (`all_unsat`) | no: fixture only |
| M2 | per-pair tableau, env only | #76 first-pair `≤n` merge (both flags off) | R1, HermiT-confirmed FP (`maxmerge_fp`)¹ | no: fixture only (pizza unaffected) |
| M3 | wedge clausifier | #78 naming clause on `var` | R1 over baseline (`neg_disjunct_forall`); HermiT confirms the miss¹ | no: fixture only |
| M4 | expression surfaces | probe injects only `Q ⊑ CE` | L6 | yes: pizza, ro, sulo, bibtex and 6 fixtures |
| M5 | `disjoint` | told disjointness propagated upward | L7 | yes: sulo, and `disjoint_up` |
| M6 | `realize` | pseudo-model prune inverted | L10 (`realize_disjunction`) | no: fixture only, though ro and pizza have individuals |
| M7 | classify unsat probe | a cut probe published as unsat (env `RUSTDL_UNSAT_PROBE_MS=1 RUSTDL_LABEL_HEURISTIC=0`) | L3; also L4 on ro | yes: pizza, ro, sulo, bibtex |
| M8a | EL saturator (shared) | #114 non-atomic GCI domain head dropped | **nothing** | **not caught** |
| M8b | conversion, D4 (shared) | `Functional(d)` + `≥1 d` read as unsat | nothing in the first run; since step 1.5, U1 (`functional_data_min1`, an oracle check, not a cross-command law) | no: fixture only |
| M9 | classify JSON | a class grouped as equivalent to its parent | L2, L1, L8 | yes: all four |
| M10 | `disjoint` | inconsistency guards removed | L5 (`inconsistent_small`) | no: fixture only |
| M11 | `individuals` | every probed pair published as different | L11 (`individuals_three`) | no: fixture only |
| M12 | `--saturation-only` JSON | one reversed edge (structural) | L8 | yes: all four |
| M13 | conversion, n-ary operands (added by #573) | #538 for `DifferentIndividuals`: `(:a :a)` read as a ≠ a, a false inconsistency | U1k (`nary_duplicate_538`'s HermiT-backed label) and L5: `instance`, `instances-expr` and `realize` still answer, so the fault is not fully shared² | no: fixture only |

² M13, measured 2026-11-25 on main 2f1b2148 plus #573 (quick set, no `--hermit`): U1k 1
violation, L5 5. A fault every surface shares would leave only U1k; the self-test covers that
shape on fabricated operands. A shared variant through `DisjointClasses(:B :B)` cannot be
adjudicated: HermiT also reads that axiom's operands as a list and calls the KB inconsistent.

¹ **The HermiT part of these labels cannot be checked from the record.**
- The 2026-11-02 run wrote to `mktemp` directories that no longer exist, and before #502 a
  missing JVM gave "unavailable" silently.
- **The catches stand without HermiT:** `detect.py` also counts discrepancies over the
  unmutated control.
- Re-run on main 5753fbc5 with #502: the #76 sabotage on `maxmerge_fp` is HermiT-refuted (`R1`,
  `refutes`).

**Not caught by any cross-command law: M8a and M8b, and that is structural.** Both faults sit in code every surface
shares (the EL saturator; conversion), so `classify`, `subclass`, `sat` and the expression
queries all agree on the wrong answer: M8a loses the entailed `X ⊑ Z` everywhere, M8b makes
`C` unsatisfiable everywhere. Cross-command laws compare rustdl with itself, so they cannot see
a fault on a shared path; only an oracle diff can (the FP=0 closure-diff net for M8b's false
unsat, the MISSED net for M8a's miss), and only on an ontology that carries the shape.

### Which other gates see M8a and M8b (#363 step 1.5)

Measured 2026-11-02 on 7c038ba3 (each cell compared with an unmutated control under the same
settings). "Didn't run" in every arm: the 84 `#[ignore]`d tests of the default suite, and the
`alehif-test` and `notgalen` blocks of the FP=0 net (fixtures absent).

| gate | M8a | M8b |
|---|---|---|
| default `cargo test` (core, saturation, reasoner, cli; what CI runs) | **caught**: 3 tests in `gci_domain_nonatomic_head.rs` | not caught: the D4 tests pinned only the `≥2` side |
| FP=0 closure-diff net (`konclude_closure_diff`, local) | not caught | **not caught although it fired**: 41 classes of `ore_ont_10080` unsat (Konclude 0, control 0), net read FP=0 |
| per-pair FP gate | not caught | not caught (no fixture carries the shape) |

**Why the net missed M8b.** `oracle_diff::aligned_closures` excludes
`oracle_unsat ∪ rustdl_unsat` from BOTH sides before diffing pairs, so a class rustdl wrongly
calls unsatisfiable never reached the comparison. A false unsat is the strongest false positive
(the class is subsumed by everything), and neither net could report one.

**Fixed (#363 step 1.5).** `oracle_diff::unsat_diff` compares the unsat SETS; every in-repo
consumer now uses it:

- the FP=0 net (`unsat_FP`/`unsat_MISSED` on each `[fp0]` line; unsat FP is folded into the
  gated FP and counted by `closure-diff.sh`, unsat MISSED is informational);
- the ore-10080 deadline test, both anytime sweeps (unsat FP gated at every deadline), and the
  global-deadline differential (unsat sets must match);
- the per-pair gate;
- `owl-dl-bench matrix` (separate `unsat_fp`/`unsat_missed` columns, since `fp` counts pairs);
- the laws harness: new ratchet **U1** against the Konclude oracle, or a spec's hand-checked
  `known_sat` list on synthetics; never budget-exempted, HermiT-adjudicated like R2.

The oracle reader also counts `SubClassOf(C, owl:Nothing)`, the form OWLAPI-based oracles
(ROBOT/HermiT) write, as unsat; without it a correct unsat class would read as an unsat FP.

After the fix, unmutated main: every fixture present reports `unsat_FP=0` (galen, ore-10080,
ore-10908, ore-15672, sio, wine, bibtex, ro, sulo, the ontostart pizza in both nets, and the
Stanford pizza at 499 = 499); the laws quick set has 5 U1 comparisons, all agreeing. With M8b
applied: the net fails on `unsat_FP=41` at `ore_ont_10080`, the new default-run
`data_axioms::tests::functional_dp_min1_is_not_unsat` fails, and U1 reports 2 violations on
`functional_data_min1`. So **M8b is now caught in CI** (the unit test) and locally (net, U1).

Still open: M8a is caught only by its own canaries; no oracle gate carries its shape (0 of 157
ORE GCI-domain ontologies have a non-atomic head). The inconsistent-oracle branch of
`unsat_diff` is covered by unit tests only: no fixture oracle puts `owl:Thing` in its
`owl:Nothing` group. The harness repo's scorers had the same exclusion. `normalise.compare`,
`missed-net` and `cross-check.sh` were fixed in owl-reasoner-harness#2 (merged as 8060fc94),
with no movement in the recorded MISSED baselines. `release-corpus-report` compares arms with
each other, not with an oracle, and is unchanged.

Other limits, stated:

- Six of the eleven caught mutants are caught only on a fixture written for them. The fixtures
  are now in the quick mode, so the unmutated engine is checked against those shapes from now
  on, but the curated corpus alone would have missed M1, M2, M3, M6, M10 and M11.
- M12 is structural: `classify` unions the saturation closure, so no engine fault can break L8;
  M12 only shows the law's plumbing works.
- Mutant choice is a sample of fault classes, not coverage. Four mutants were inert on their
  first fixture or settings and were corrected before the runs (M3: the saturator matched an
  identical `∀` body; M5: the pair is visited in the other order; M7: the label heuristic
  answers before the probe; M10: the `disjoint` command has three guards).

With the fixtures in the quick mode, every hard law now has checks on the unmutated engine
(control run: L4 1, L11 10). In the first full run (30 ontologies) L4 and L11 had **0 checks**:
`classify --json` on `family.ofn` reports `consistency_undetermined: true` on a slow host (so
neither L4 nor R3 applies there), and `individuals` was killed at 30 s on pizza and ro.

The quick mode is a local gate:
`cargo test --release -p owl-dl-cli --test cross_command_laws -- --ignored`.

## Generated-ontology oracle net (#363 step 3)

`scripts/gen/` (see its README) generates small, legal OWL 2 DL ontologies:
- 4–10 classes, 2–4 roles, 0–2 data properties, 0–3 individuals and 3–15 axioms;
- drawn from 11 construct families;
- regularity and simplicity by construction.

It runs `classify`, `classify --saturation-only` and `consistent` on each case, and scores
the answers against what Konclude and HermiT **both** agree on. A case where the peers
disagree or fail is counted and never scored. FP kinds are never exempted for a budget cut.
A miss is a finding only where rustdl claims completeness (`completeness_guaranteed`, or the
`consistent --json` gates); otherwise it is "exposed", a limitation rustdl declares.

Measured 2026-11-03 on 7b5c0f9f (0.4.42): seed 20261103, default profile, cores 92–94,
peers capped at 60 s, rustdl at 30 s. Seeds and generator hashes: `scripts/gen/seeds.txt`.

**Control, N = 2000: no findings, so 0 false alarms.**

| bucket | cases |
|---|---:|
| clean | 1945 |
| peer-disagree | 32 |
| peer-fail | 12 (Konclude: 10 timeouts, 2 failures; HermiT ok on all) |
| exposed | 10: 17 misses (13 pairs, 4 unsat classes), each under a declared limitation (trusted Sat refutations on 7 cases, a deadline on 3, case 1646 has both, `completeness_guaranteed: false` alone on 1) |
| rustdl-fail | 1 (case 1283, below) |
| invalid | 0 (HermiT accepted every file as legal) |
| finding | **0** |

Two more control cases have a classify pre-check consistency miss (`consistent: true` on a KB
both peers call inconsistent): case 475, bucketed clean because that tier is informational, and
case 1283. The two targeted controls below add 1000 cases, also with 0 findings.

**What the scored cases exercised.**
- **The guaranteed tier is thin.** Of the 1794 agreed-consistent cases, 79 (4.4%) report
  `completeness_guaranteed: true`. So a classify miss could be a finding on only those.
  **"0 findings" here is not evidence of completeness.** The `el_guaranteed` profile below
  (step 3a) puts 99.8% of cases in that tier and finds guaranteed-tier misses on unmodified
  main in 101 of 1000 cases.
- **The oracle branches all got real cases:** 162 agreed-inconsistent, 283 with a
  Thing-equivalent class, 537 with an unsat class.
- **Noise floor.** A control-vs-control rerun of the first 500 cases differs on 0.
- **Load-driven deadlines.** Under load, a per-pair deadline can fire in one run and not the
  next. `detect` therefore reports exposed-tier differences whose arm says `incomplete: true` as
  "budget-cut", and never counts them (see M8a below).

**Peer disagreements (32, not scored).**
- 31 are HermiT reporting more than Konclude:
  - 21 Konclude-consistent and HermiT-inconsistent;
  - 5 unsat classes;
  - 3 Thing-equivalent classes;
  - 2 pairs.
- 1 is Konclude reporting a Thing-equivalent class HermiT lacks.
- rustdl sides with HermiT in 30 of 32.

The 2 where it sides with Konclude are unadjudicated:
- **case 723**: HermiT has `C4 ⊑ C7`;
- **case 1725**: HermiT has `C1` unsatisfiable.

JFact (via robot) sides with Konclude and rustdl on both, so HermiT's claims stand 1 against 3.
rustdl reports `completeness_guaranteed: false` on both, so they would be exposed-tier either way.

**A known oracle defect, and the blind spot it makes.** The 21 Konclude-consistent /
HermiT-inconsistent cases all declare a named individual. There are two shapes:
- **5 are `ReflexiveObjectProperty(r)` + `AsymmetricObjectProperty(r)`** (fixture
  `scripts/gen/fixtures/konclude-reflexive-asymmetric.ofn`). Konclude answers that pair
  correctly with no individual, and says consistent once one is declared, even with no
  assertion about it.
- **16 are ABox role assertions** (`r(a,a)` or `r(a,b)`) that break `Asymmetric`,
  `Irreflexive` or `DisjointObjectProperties`, some through the role hierarchy, plus one
  `EquivalentClasses(C ObjectComplementOf(C))`.

HermiT, JFact (checked on the fixture) and rustdl say inconsistent. The oracle rule stays
"both peers must agree", so **these inconsistencies are never scored**: a rustdl miss of this
kind would be invisible to the net.

**A third shape (#490, 2026-11-11): a functional role into a nominal cover.** Fixture
`scripts/gen/fixtures/konclude-functional-nominal-cover.ofn` (9 axioms, from the #490 PR-2 fuzz,
seed 144). `i3` differs from `i0`, `i1` and `i2`, so `⊤ ⊑ {i2, i0, i1} ⊔ C2` puts it in `C2`;
`C2 ⊑ ∃r1.∀r0.{i1}` with `r1` functional and `r1(i3, i0)` gives `i0 : ∀r0.{i1}`; `r0(i0, i2)` then
forces `i2 = i1`, against `DifferentIndividuals(i1 i2)`. HermiT (`InconsistentOntologyException`)
and rustdl say inconsistent; Konclude says consistent. This is a wrong "consistent", not an
under-report, so the same "both peers must agree" rule leaves it unscored.

**rustdl-fail, case 1283 (#437, fixed).** `consistent` and `sat` failed with
`ReasonError::NoVerdict` ("bug indicator") instead of answering or giving up with exit 3.
#437 removed the cause (a `Self(r⁻)` self-loop livelock); since #449 any `NoVerdict` that
reaches the CLI is `unknown`, exit 3. Since #462 every other command keeps its own output on a
`NoVerdict`: `incomplete` (or `status: "unknown"`) plus a `no_verdict` / `no_verdict_pairs` field
for a probe with no deadline, still with #449's note and exit 3. On a budgeted probe a `NoVerdict`
is the routine decision-depth cut (#288) and sets only `incomplete`.
- Shrunk under peer agreement to 5 axioms (consistent KB) and 6 axioms (inconsistent KB).
- It fails in about 5 s; the 13-axiom original takes 18–24 s.
- classify answers the 5-axiom KB correctly.

**Sensitivity.** Each mutant runs on the first B = 500 cases. A detection is a new result in
the mutant's run that the control run lacks on the same case under the same env. It counts if
it is finding-tier, or exposed-tier with no deadline in the mutant's arm.

| mutant | detected at B | cases | first case | kind (tier) | note |
|---|---|---:|---|---|---|
| M1 | **yes** | 1 | 160 | consistency-FP on classify's `consistent` (finding) | |
| M3 | **yes** | 2 | 198 | pair-MISSED (exposed, no deadline) | 5/5 runs per arm identical |
| M7 | **yes** | 209 | 0 | unsat-FP (366), consistency-FP (7) | under its env; the env's own control has 0 findings and 41 exposed. Pre-declared as a likely non-detection; it was not |
| M8a | no | 0 | – | – | pre-declared. At N = 2000: 0 (3 budget-cut, 1 pre-check difference). Targeted `el_only`, 500: 0 (1 budget-cut). Every candidate gave identical answers in both arms on rerun |
| M8b | no | 0 | – | – | **not** pre-declared. At N = 2000: 1 (case 1560, unsat-FP, `C ⊑ ¬A ⊓ ≥1 d` + `Functional(d)`). Targeted `data_heavy`, 500: 2 (cases 202, 361, unsat-FP) |
| M9 | **yes** | 340 | 1 | pair-FP (also satonly-FP) | |
| M12 | **yes** | 304 | 1 | satonly-FP | structural, as in the laws harness |

So 5 of 7 are detected within B. M8b is detected at N and under its targeted profile. **M8a
is not detected anywhere.**

M8a and M8b live on paths every surface shares (the EL saturator, D4 conversion). The
cross-command laws cannot see them; only an oracle can, and only on an input with the shape.
The generator rarely draws those shapes:
- M8b needs `Functional(d)` with `≥1 d` reachable by D4: 1 of 2000 default cases, 2 of 500
  `data_heavy` cases.
- M8a needs a pure-EL KB with a non-atomic GCI domain head and an entailment that depends on
  it: 2 of 500 `el_only` cases have the head, and the mutant changes no answer on either.

Each detection is shrunk under peer agreement, at the tier it was found, to a fixture in
`scripts/gen/fixtures/mutants/`. The unmutated build shows no such finding on any of them.
- M1: 4 axioms (every named class unsatisfiable on a consistent KB);
- M3: 6 axioms, carrying `∀r.(B ⊔ ¬C)`;
- M7: 1 axiom (timing-dependent: it fired in 20 of 20 runs on one core, and in 9 of 12);
- M8b: 2 axioms;
- M9 and M12: 1 axiom each.

Out of scope, because the net does not query those surfaces: M4, M5, M6, M10, M11. M2 is an
env sabotage of the per-pair path.

**Limits.**
- The oracle is agreement-only, so it is blind where the peers disagree: the 21 ABox and
  role-characteristic inconsistencies above, and the unadjudicated cases.
- The guaranteed tier covers 4% of scored cases, so this net mostly tests soundness, not
  completeness.
- One default profile and seed: the family weights decide what is reachable (M8a, M8b).
- Exposed-tier results are budget-sensitive under load.
- The net does not run in CI: a 2000-case control took 89 minutes on 3 cores, against the
  plan's estimate of about 25.

### A guaranteed-tier profile: `el_guaranteed` (#363 step 3a)

The default profile rarely stays inside rustdl's pure-EL gate, so `completeness_guaranteed`
held on 4% of its cases. The `el_guaranteed` profile is a separate generator (`ElCase`) that
emits only what `is_pure_el` admits:
- EL concepts (atomic, ⊓, forward ∃, ⊤, ⊥);
- atomic `DisjointClasses`;
- forward sub-roles, length-2 chains, transitivity and role equivalence;
- atomic domain and range;
- non-atomic domain heads only as the GCI `∃r.⊤ ⊑ X`.

Half the cases carry a planted #114- or #81-shaped motif, recorded as `# motif:`.

The default, `el_only` and `data_heavy` outputs are unchanged: all 3000 earlier cases
regenerate byte-identically, checked in full.

Measured 2026-11-03 on 21b1986e: seed 20261106, N = 1000.

| | result |
|---|---|
| `completeness_guaranteed` | **998 of 1000** scored cases (99.8%); 100% on motif-free cases. Both exceptions (cases 64, 731) are the pre-declared #108 exit (now `has_uncovered_chain_range`, #840) |
| buckets | 899 clean, **101 finding**; no peer disagreement, peer failure, rustdl failure or invalid case |
| findings | all guaranteed-tier misses (146 pairs and 50 unsat classes over the 101 cases); **0 FP** |
| control-vs-control | 0 of 500 differ |
| M8a (pre-declared: detected within B = 500) | **held**: 103 of 500, first at case 2, all finding tier; 211 of 1000. Fixture `fixtures/mutants/M8a.ofn`: motif 1's three axioms |
| guaranteed rate (pre-declared ≥ 50%; expected ≥ 80%) | **held**: 99.8% |

**The 101 findings on unmodified main have two mechanisms, both about `∃r.⊤`.** Every case is
attributed by an entailment-preserving rewrite that makes the miss disappear. On every rewritten
file the miss disappears with `completeness_guaranteed` still true, so the route does not change.
The attribution is **sequential**: the range rewrite is tried first. The ⊤-filler rewrite repairs
the range gap at every depth as well, so some of the 89 also contain a nested instance of
mechanism 1.

1. **12 cases: the ⊤-witness for `X ⊑ ∃r.⊤` never receives `Range(r)`.** The minimal case is
   `X ⊑ ∃r.⊤`, `Range(r,F)`, `∃r.F ⊑ W`, which misses `X ⊑ W`. CLAUDE.md records the
   subsumer-less witness as a design decision (`topwitness.ofn`). **Closed by #435:** the
   witness now stands for the set of `r`-successors and carries the ranges of `r` and every
   `⊤ ⊑ C`.
2. **89 cases: `∃s.⊤` below the top level has no lowering.** `atomic_or_tseitin_body_with_extras`
   has no `Top` arm, so a nested `∃r.∃s.⊤`, or a domain-GCI head containing `∃s.⊤`, returns
   `None` and the axiom is dropped. The minimal case is `X ⊑ ∃r.∃s.⊤`, `∃r.∃s.⊤ ⊑ W`, which
   misses `X ⊑ W`.
   **Closed by #436:** a nested ⊤ filler lowers by position. In a fact or head it is the
   ⊤-witness with its range folds; in a trigger it is a ⊤-marker that any `s`-successor fires.
   The `el_guaranteed` rerun on the fix gives 1000 of 1000 cases clean, against 899 before.

They share a root: a ⊤ filler has no typed representation, an untyped witness at the top level
and nothing below it. One fix can close both, provided the range part lands first. Both are
confirmed by Konclude and HermiT (`work-363-gen/el/repro/` holds the reproducers and their
oracle records), and missed by `classify` and `subclass` alike. In
both, the gate certifies completeness and the engine drops the inference: the D10 shape. The
curated corpus does not carry either; the FP=0 net reports MISSED=0 on every fixture. Issue
drafts went to the manager; no fix is in this change.


### A role-polarity profile: `polarity`, with realize and per-class `sat` arms (after #526–#528)

#526, #527 and #528 were role-polarity bugs: an inverse role `r⁻` read as `r`. The default profile could not see them:
- role characteristics, disjoint roles and role assertions were drawn on named roles only;
- there was no negative role assertion;
- `r⁻` appeared in 15% of class expressions only;
- the ABox was optional;
- there was no instance or realize arm.

The `polarity` profile (`PolarityCase`, its own RNG stream; see `scripts/gen/README.md`) draws signed roles in every role-consuming axiom kind and gives every case an ABox. Half the cases carry a planted motif shaped after one of the bugs or an unread spot, as an `ok` variant or a `ctl` control. `run.py run --realize --sat` adds three arms:
- `realize` and `realize --saturation-only`. The peers classify an `N_x ≡ {x}`-augmented copy, so `x : C` iff `N_x ⊑ C`, with agreement computed per projection.
- `sat` for every declared class.

Measured 2026-11-15: seed 20261115, N = 1000, generator `57c988e466c5`. The cases ran on cores 84–91, with peers capped at 60 s and rustdl at 30 s.

**Calibration, with the criteria declared before any run** (detections confirmed by a serial recheck; `budget_cut` and `pre_check` never count):

| arm (pin) | criterion | result |
|---|---|---|
| K1: `818df9b9`, which has #526, #527 and #528 | ≥1 detection each on `told_edge`, `p7_*`, `p5`, `p8_*` | **held**: 39 cases, 39/39 confirmed. `told_edge` 21 + 1 unplanted (`type-FP`); `p7` 9, `p5` 4, `p8` 4 (`consistency-FP`) |
| K2: `abd26078`, which has #526 only | ≥1 on `told_edge`, 0 on `p7`/`p5`/`p8` | **held**: 22 cases, all #526 (21 + 1 unplanted); 22/22 confirmed |
| M13: `apply_max` counts `≤n r⁻` over `r`-successors (`scripts/gen/mutants/M13.patch`) | ≥1 detection in cases 0–499 | without the `sat` arm, thin: 2 exposed (`type-MISSED`). **With the `sat` arm, held**: 24 cases (7 `sat-FP`, 17 exposed, 19 of them on `card_inv`), 24/24 confirmed |
| M14: the wedge's predecessor count drops `flip()` (`M14.patch`) | ≥1 detection in cases 0–499 | **held**: 14 cases (3 FP: a `pair-FP` on `forall_inv_tbox`, a `pair-FP` and a `consistency-FP` unplanted; 11 exposed, 7 on `card_inv_abox`), 14/14 confirmed |

So `apply_max` on `r⁻` is reached on the per-query `sat` surface, and hardly at all on the classify, consistent and realize arms. The wedge's `≤n` predecessor count is reached on the consistent and classify arms.

**Control on main `5b12e558` (pin `rustdl-526-0945b5b6`, same tree), all five arms plus `sat`:** 932 clean, 20 exposed, 45 peer-disagree, 3 peer-fail, and **0 findings**. Each exposed case was shrunk. 19 are misses that both oracles confirm, attributed and filed; one (00456) did not reproduce on the shrink's serial check:

| family | cases | issue |
|---|---|---|
| the consistency wedge never sees `NegativeObjectPropertyAssertion` (trusted Sat) | 00111, 00219, 00250, 00271, 00287 | #532 |
| the wedge under-enforces `Reflexive` with `≤0`, and `InverseFunctional(s)` with `s ≡ r⁻` (trusted Sat) | 00656, 00847 | #535 (with #532, under one umbrella: the trusted wedge accepts inconsistent ABoxes) |
| classify omits a nominal + ABox pair that `subclass` proves, with no signal | 00474, 00631, 00863 | #533 |
| per-query `sat` misses unsat or inconsistency with an inverse `DisjointObjectProperties` operand (classify is right) | 00105, 00108, 00143, 00418, 00642, 00794, 00880, 00972 | #534, fixed: re-run on the fix, `sat` agrees with classify on all 57 class queries (41 disagreed on main 0d6444d4) |
| realize / instance on an ABox made inconsistent by a negative assertion: a definite wrong `no`, unflagged (the gate certifies what the saturation route drops) | 00730 | #536 |
| not reproduced on the serial shrink check | 00456 | none |

**Peer disagreements (45, not scored), settled on semantics.** Every one is Konclude-consistent and HermiT-inconsistent, with rustdl agreeing with HermiT. All 45 contain an `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` axiom. Six of them, two per kind, were shrunk by hand (cases 3, 87, 106, 195, 200, 377). Every core uses the axiom's `r⁻` form and is inconsistent by the semantics, so Konclude under-reports on inverse forms of these characteristics (as on #530's three controls). The other 39 are attributed by grouping only and were not individually shrunk.

**Denominators** (scored = both peers agree; the type count is individuals whose types the peers agree on):
- 952 agreed cases, 676 agreed-consistent, 2,685 individuals scored, 6 cases with a types-only peer disagreement.
- Thin spots:
  - the consistent `p8` forms (`p8_inv_under_func`: 1 consistent case; `p8_named_under_func_inv`: 3; `p8_mixed`: 10);
  - Konclude's under-report removes 16 of 27 `p6_asymmetric` cases, 10 of 22 `p6_irreflexive` and 11 of 33 `p9`.
- A zero there is weaker than elsewhere.

**What a motif does not discriminate.** `Asymmetric(r⁻)` ≡ `Asymmetric(r)` and `Irreflexive(r⁻)` ≡ `Irreflexive(r)`, so the `p6` motifs only check that the `r⁻` spelling is not mishandled; they cannot tell a polarity drop from a correct reading.

**The `sat` arm's failures.** The `sat` arm originally scored a per-class `fail` or `timeout` as nothing; Fable's review caught it. `sat` refusing an inconsistent KB is now a verdict (a consistency-FP when the peers say consistent), and any other failure on an agreed-consistent case makes the arm a `rustdl-fail`. The stored runs were checked against the fix: in both the control and M13, 0 failures fall on agreed-consistent cases. All 2,136 control failures (933 in M13) are `sat` refusing an inconsistent KB or a peer-disagree case, so the reported results stand.

**Not covered:** data properties (weight 0), `subclass` / `explain` per pair (the `sat` arm only), and ontologies above 10 classes and 16 axioms.

**Cost:** about 1.9 core-h in all. That covers the oracle on 1,000 augmented cases (2.3 CPU-s per case, mostly HermiT's JVM start), the rustdl arms, two mutant builds, rechecks and 26 shrinks. The first 100 control cases are counted at their wall × cores bound. A `time` around `run.py` undercounts: the pool's forkserver workers are never reaped into it. `run.py` therefore records each case's CPU from inside the worker.

### A universal-role profile: `universal` (after #624)

#624 (#543 part 2) states the Direct-Semantics meaning of each foldable use of `owl:topObjectProperty` as built-in axioms, which are new positive derivations. No other profile emitted a top property.

The `universal` profile (`UniversalCase`, its own RNG stream; see `scripts/gen/README.md`) puts top in these positions, all of which HermiT accepts as OWL 2 DL: `∃`, `∀`, `≤0`, `≥1`, `hasValue`, Domain and Range, `Reflexive/Symmetric/Transitive`, `r ⊑ top`, `top ⊑ r`, positive and negative assertions, and `d ⊑ topDataProperty`. Half the cases have individuals with told types. In about half of those, a **licensed-fold motif** is planted for the conditional folds:
- the four forms are `∃u.X ⊑ B`, `≥1 u.X ⊑ B`, `B ⊑ ∀u.¬X` and `B ⊑ ≤0 u.X`;
- variant `lic` gives `X` a told instance, directly or through a told subclass;
- variant `unlic` gives a told instance to an unrelated class only.

Measured 2026-11-28 with seed 20261128, N = 1000, generator `7ae4404de302` and pin `rustdl-control-ac7ff1ee` (main ac7ff1ee).
- **Arms:** `classify`, `classify --saturation-only`, `consistent`, `realize` and `sat`.
- **Setup:** cores 33–34; peers capped at 60 s, rustdl at 30 s.
- **The earlier run:** before the motif, generator `8efe7762dc2b` (N = 1000) also gave 0 findings. Its MU1/MU2 calibrations are below.

**Calibration, with the criteria declared before any run:** each mutant must be detected within B = 500.

| mutant | fault | bodies | detected | first | tier |
|---|---|---|---:|---|---|
| MU1 | the licence check is gone: every atomic class counts as non-empty | `8efe7762dc2b` | 131 of 500 | case 0 | all finding (pair, unsat, consistency, type FPs) |
| MU2 | `∀u.X` folds to ⊥ for any filler | `8efe7762dc2b` | 65 of 500 | case 1 | all finding (unsat, consistency, pair FPs) |
| MU3 | an unrelated class's told instance licenses the fold, so the licence comes from the wrong class | `7ae4404de302` | 49 of 500 | case 3 | all finding (2 of them under a budget cut); 6 more cases differ only in exposed misses, 3 of them budget-cut |

**Control, N = 1000: 0 findings.**

| bucket | cases |
|---|---:|
| clean | 757 |
| exposed | 202: misses rustdl declares possible (`completeness_guaranteed: false`, or a `consistent --json` gate) |
| peer-fail | 33: Konclude crashed on 31 (rc = −11, 22 of them with `top ⊑ r`) and timed out on 2; HermiT was ok on all |
| peer-disagree | 8 (below) |
| finding | **0** |

**The scored fraction is 959 of 1000.** "0 findings" means two things:
- no false positive on the 959 scored cases;
- no miss on the 30 cases with `completeness_guaranteed: true`.

The guaranteed tier is thin: it is 30 of the 824 scored cases rustdl calls consistent. `completeness_guaranteed` requires the pure-EL gate, and of the 794 non-guaranteed cases, 744 also have trusted-Sat refutations and 569 set `universal_role_ordinary`. So **this profile mostly tests for false positives**, which are scored at every tier. Six cases (8, 201, 338, 706, 733, 759) are inconsistent KBs that rustdl calls consistent. Each one sets `universal_role_ordinary` in `classify` and in `consistent`, so each is exposed, not a finding.

**Licensed motifs: does the control exercise the fold?** Scored cases by form and variant, over all 1000; MU3 detections are over cases 0–499 (6 `lic`, 42 `unlic`, 1 without the motif):

| form | `lic` scored | `unlic` scored | consistent `lic` with the consequence derived | MU3 detections, `lic` / `unlic` |
|---|---:|---:|---:|---:|
| `∃u.X ⊑ B` | 20 | 33 | 17 of 17 | 1 / 9 |
| `≥1 u.X ⊑ B` | 29 | 30 | 23 of 23 | 1 / 10 |
| `B ⊑ ∀u.¬X` | 28 | 29 | 20 of 20 | 1 / 12 |
| `B ⊑ ≤0 u.X` | 28 | 29 | 19 of 19 | 3 / 11 |

- **How "derived" is read:** I reran classify on every scored motif case. For `∃` and `≥1`, "derived" means every satisfiable named class reaches `B`, since rustdl reports `B ≡ ⊤` as rows, not as an equivalence group with `owl:Thing`. For `∀` and `≤0`, it means `B` is unsatisfiable. The remaining `lic` cases (26 in total) are inconsistent KBs.
- **The check says both yes and no:** on the `unlic` controls it reads "not derived" on 94 of the 106 consistent cases. Of the other 12, 10 still derive the consequence with the motif axiom deleted (`B` is ⊤ or unsatisfiable for reasons unrelated to `X`). In the remaining 2 (cases 132 and 967), the oracle infers instances of `X`, so the fold is licensed after all. None of the 12 is a finding.
- **My first check was wrong:** it looked for `owl:Thing` in an equivalence group, so it read 0 on `∃` and `≥1`. Inspecting case 23 showed the row form.

**Peer disagreements (8, not scored), all adjudicated by hand.** HermiT misses universal-role entailments through a role above top. Konclude misses some, and in one case reports an inconsistency that has a model. Neither peer is an oracle here, and the "both agree" rule kept every case out of scoring.
- **Konclude right, HermiT and rustdl miss (4: cases 397, 690, 762, 780).** Each has `top ⊑ r`, and rustdl declares each case `universal_role_ordinary`.
  - **397:** `top ⊑ r0` makes `r0` universal, so `∃r0.C3 ⊑ C0` gives `C3 ⊑ C0`.
  - **690:** `top ⊑ r0` and `r3 = r0⁻` make `C2 ≡ ∃u.C1`, giving `C1 ⊑ C2`. `C6 ⊑ ∃u.(C0 ⊓ C2)` makes `C1` non-empty, giving `C6 ⊑ C2`.
  - **762:** `top ⊑ r1 ⊑ r2`, and `C3 ⊑ ∃r2.∀r1.C0` gives `C3 ⊑ C0`.
  - **780:** `top ⊑ r0`, so `∃r0.C2 ⊑ C8` gives `C2 ⊑ C8`.
- **HermiT right, Konclude and rustdl miss (2: cases 46, 219).** rustdl declares both under `universal_role_ordinary`.
  - **46:** `C0` has nominal members, so `C8 ≡ ⊤`. `C8 ⊑ ∀r0.(C4 ⊔ ¬C5)` with reflexive `r0` then gives `C5 ⊑ C4`. rustdl also misses `C8 ≡ ⊤`.
  - **219:** reflexive `r1` makes `C3 ≡ ⊤`, and `C3 ⊑ ∃u.∀u.(C2 ⊔ ¬C1)` then gives `C1 ⊑ C2`. Konclude found this pair on the byte-identical body in the `8efe7762dc2b` run, where the case scored as an exposed rustdl miss. **Konclude is nondeterministic here.**
- **Consistency: rustdl and HermiT right, Konclude wrong (2).**
  - **673:** `EquivalentClasses(C0 ObjectComplementOf(C0))` is inconsistent. rustdl says so with no flag.
  - **704:** Konclude says inconsistent. It has a model: `{a1, a2, c}` with `a1 ∈ C1`, `c ∈ C3`, `C2 = Δ`, and `C0`, `C4`, `C5`, `r2`, `r3` empty.

**A scorer fix found here.** `consistent --json`'s gate predated #543 and did not read `universal_role_ordinary`. The first calibration batch therefore flagged a declared miss (a non-folded `≤0 top.C`) as a finding. The gate now requires the flag to be false.

**A generator fix found here.** HermiT treats top as non-simple, so the first batch, which put top in simple positions, was 48% invalid. The profile now draws only the forms HermiT accepts, measured one file per form. Invalid: 0 of 1000.

**Not covered.**
- **#624 folds the peers can't adjudicate:** `Self(u)`, `Irreflexive/Asymmetric(u)`, `Disjoint(u, s)`, `≤1`/`=1` on top, and `topDataProperty` in a class expression. HermiT rejects these as non-DL.
- **Legal positions not drawn:** top as a property-chain leg, `ObjectInverseOf(top)`, and `EquivalentObjectProperties` / `InverseObjectProperties` with top.
- **Data ranges:** one data property at most, with top-data only as a super-property.
- **Size:** ontologies above 9 classes and 14 axioms.

**An oracle limitation, not coverage.** Konclude crashes on 22 of the 314 cases with `top ⊑ r`. Those are peer-fail and never scored, so **a rustdl error on a role above top is under-sampled**: only the `top ⊑ r` cases Konclude survived were scored.

**Cost:** about 4 core-h for the `8efe7762dc2b` run (three release builds, two 500-case calibrations, the 1000-case control). The `7ae4404de302` round added about 1.45 core-h (of the 1.5 granted): the MU3 build, its 500-case calibration, the control rerun and the derivation check. The other profiles' 5300 cases regenerate byte-identically.

### A data-range profile: `data_range` (after #589)

#589 Step 1 (#639) made every surface report `data_case_split_risk`: a data key that is not a single value meets another key of its value space with no seeded `⊑` edge, so an answer may need reasoning by cases. The older profiles drew almost no data. The `data_range` profile (`DataCase`; see `scripts/gen/README.md`) draws:
- **value spaces:** integer, decimal (including whole values past i64), double, float, boolean, string, tagged and `rdf:PlainLiteral` literals, and timezone-free dateTime;
- **forms:** every data-range and data-axiom form HermiT accepts;
- **three strata:** `el` (forms rustdl certifies), `disj` (pairwise-disjoint keys, so the flag stays clear) and `full`;
- **motifs** in half the cases: the #589 family and its controls.

**Declared before the run:**
- **D10 criterion:** a miss with `completeness_guaranteed: true`, `data_case_split_risk: false`, nothing dropped and not `incomplete` is a finding.
- **#641 tag:** a finding of #641's shape (a `DataOneOf` of whole decimals past i64 against an integer Range: a false unsat) counts as known-#641.
- **`hermit_superset` tier:** where HermiT's answer strictly contains Konclude's, rustdl is also scored against HermiT in a separate tier, adjudicated by hand.

Measured 2026-11-28 with seed 20261129, N = 1000, generator `e7934fea8a08` and pin `rustdl-control-d8229918` (main d8229918, sha256 1502a0d3d257805c). The arms were `classify`, `classify --saturation-only`, `consistent`, `realize` and `sat`, on cores 33–34, with peers capped at 60 s and rustdl at 30 s.
- **Bodies:** all 1000 are byte-identical under `e7934fea8a08`. The header hashes record when each body was regenerated: `8fcd893291fd` for 886; `1c3ea009b73b` and `855b815baeb7` for 37 each (the two stream-preserving operand fixes below); and `e7934fea8a08` for 40 (the `disj` decimal key, below). Every regenerated case was rerun on every arm and mutant.

**Legality and certification, measured one file per form before drawing.**
- **HermiT** rejects `xsd:date` and any `owl:real` literal, and accepts everything else probed.
- **rustdl** drops a timezoned dateTime literal or facet ("unsupported data range"; a timezone-free one is certified), a mixed-datatype `DataOneOf`, `DataIntersectionOf(type, enumeration)`, `owl:real` / `owl:rational`, string facets and `DatatypeDefinition`. These are declared drops (`dropped`), so the profile puts them in `full` only.

**Calibration, with the criterion declared before any run:** each mutant must be detected within B = 500.

| mutant | fault | detected | first | tier |
|---|---|---:|---|---|
| MD1 | `data_case_split_risk` always false | 20 of 500 | case 43 | all finding: misses promoted from exposed to certified (15 pair, 13 unsat, 1 consistency), plus 16 in the `hermit_superset` tier |
| MD2 | `OrdRange::subset` / `FloatRange::subset` ignore bound openness | 6 of 500 | case 15 | all finding (pair FPs) |
| MD3 | `IntInterval::capacity` one too small | 15 of 500 | case 25 | all finding (sat, unsat, consistency, type FPs), plus 2 in the `hermit_superset` tier |
| MD4 | `decimal_as_int` always `None` | 19 of 500 | case 2 | 14 finding (17 certified pair misses, 5 unsat FPs), 5 exposed; plus 1 in the `hermit_superset` tier |

**`detect` was blind to promotions.** It compared (kind, witness) only, so a miss the control exposes and the mutant certifies did not count. MD1 first read 0 of 500. Inspecting case 43 (exposed in the control, a finding under MD1) showed the cause. `detect` now counts a promotion to the finding tier and not a demotion, in both the main and the `hermit_superset` differential (the PR review found the second still comparing (kind, witness) only), with self-tests both ways. The earlier profiles' mutants were FP-detected, so none of their figures changes.

**Control, N = 1000: 14 findings, all known-#641, and no other finding.**

| bucket | cases |
|---|---:|
| clean | 790 |
| exposed | 112: declared misses: `dropped` 46, `data_case_split_risk` 45, trusted-Sat refutations 2, `incomplete` 1 (classify) |
| finding | **14, all known-#641** |
| peer-disagree | 72 (below) |
| peer-fail | 12: Konclude timed out on 9 and failed on 3; HermiT was ok on all |

- **Known-#641, 14 cases:** each is the `big_dec_int/ent` motif, and rustdl calls P (and whatever P makes unsat) unsatisfiable in `classify`, `--saturation-only` and `sat`.
  - Each reproduces on a serial recheck.
  - Each finding disappears when the two values become `1.0` / `2.0` (#641's own control).
  - Case 848's four pair FPs go with it.
  - **This is the positive control:** the instrument finds a known false unsat.
- **Certified tiers.** Of the 896 scored cases rustdl calls consistent, 276 are certified with no split risk:
  - `disj`: 210 of 210 (209 before the PR review: its decimal key `< -5.0` met the integer key `≤ -3` across properties, since the #589 detector is role-blind; it is now `(5.1, 5.9)`, and a self-test checks the planned keys pairwise);
  - `el`: 55 of 370, because the flag hits 315 of them;
  - `full`: 11 of 316.

  `certificate_conflicts` is empty: no certificate was issued alongside the flag, a drop or a deadline. **No D10 finding.** Since no certified miss occurred, there is no classify vs `--saturation-only` difference to report on one.
- **A divergence found here, not a finding.** Case 917 (`DisjointClasses(:C2 :C2)`) was a certified unsat miss. rustdl reads n-ary operands as a set (#538, `collapsed_operands`, by design), while both peers read a list.
  - The generator no longer repeats an operand. A self-pairing bug, `DisjointDataProperties(:d1 :d1)`, was found and fixed the same way.
  - The scorer exposes a miss under `collapsed_operands`.
  - Both fixes preserve the RNG stream. The 74 changed cases (38 and 37, with case 784 in both) were regenerated and rerun on every arm and mutant.

**The `hermit_superset` tier (69 cases): no findings.** Every rustdl miss there is declared: 63 pair, 19 unsat and 20 sat misses, and one inconsistent KB (case 657, counted at both the pre-check and the exposed tier). MD1, MD3 and MD4 are detected in it as well (above).
- **"Strictly contains" is checked on every Konclude entailment.** After the PR review, a Konclude pair counts as contained only if HermiT lists it, makes its subject unsat or its object ⊤; Konclude's ⊤-equivalences must be HermiT's; identical answers are not a superset. Recomputed over the 72 disagreements, it selects the same 69 cases.

**Peer disagreements (72, all attributed).** Konclude misses data entailments that HermiT finds; the reverse happens only for dateTime covers.
- **HermiT right, Konclude misses (69):**
  - 32 are the planted `ent` consequence: covers by points, subranges, integer sign or boolean values, Range narrowing, and counting.
  - 12 are explained by it: adding the planted consequence as an axiom makes Konclude agree with HermiT.
  - 25 were adjudicated by hand, and every one is HermiT-right:
    - counting in a finite set: `≤n` over n values is ⊤; `=3` or `≥3` over two values, or over one under a Range, is ⊥;
    - an empty `DatatypeDefinition` or complement;
    - Range narrowing;
    - a functional clash.

  rustdl misses most of these too, each under a declared reason.
- **Konclude wrong, HermiT and rustdl right (3: cases 225, 247, 720).** These are dateTime `range_cover/ent` cases: `[2020-01-01, 2021-01-01]` split at 2020-06-01 into an inclusive and an exclusive piece.
  - OWL 2 orders dateTimes by XSD 1.1's partial order. A timezoned instant within 14 h of the timezone-free split point is in P's range but neither ≤ nor > that point, so the cover does not hold.
  - The generator's `ent` label is wrong for dateTime, and the docstring says so. Scoring never reads labels.

**Not covered.**
- **Signed zero, NaN and INF:** a later add-on once #640 (#590) lands.
- **Not drawn:** `owl:real` / `owl:rational` literals (HermiT rejects them), `xsd:date`, bare `rdf:langString`, `HasKey`, and more than 3 data properties plus the motif property.
- **Thin certified tier in `el`:** 55 of 370, because the #589 detector is coarse (role-blind). A miss in `el` is mostly exposed, and MD1 shows what it hides.
- **Dropped forms** are scored for FPs only.

**Cost:** about 2.7 core-h, including the PR review's 40-case rerun:
- 5 release builds, about 1.1 core-h;
- legality probes, the smoke batch and adjudication peer runs, about 0.4;
- the 1000-case control, 0.94;
- four 500-case calibrations with cached peers, about 0.1.

The other profiles' 6000 bodies (every seeds.txt row) regenerate byte-identically.

### A signed-zero profile: `data_zero` (after #590)

#590 (#640) made rustdl follow OWL 2 (Structural Specification §4.2): literal values by **identity** (`-0.0 ≠ 0.0`), facets by **equality** (`[0, 0]` holds both). The `data_zero` profile (`ZeroCase`; see `scripts/gen/README.md`) puts one zero motif in every case, on fresh `m`, `P` and `Q`, and adds both zeros to the float and double pools in half the cases.

**The peers depart from the spec**, measured on 64 probe files (one per motif, variant, datatype and zero sign) on pin `rustdl-control-460ebf70` (main 460ebf70, sha256 b7de7bd615ea32a5).
- **rustdl** matches the spec on 60 of 64. The 4 exceptions are `z_cover/ent`, #640's documented `[0, 0]` case-split residual, which is never certified.
- **HermiT** departs on `xsd:double`: it counts `{0.0, -0.0}` as one value, reads `Functional` with both zeros as consistent, and misses the cover. It follows the spec on float.
- **Konclude** collapses the zeros: it derives `hasValue(-0) ⊑ hasValue(+0)` and the `ctl` cover, and misses counting, `Functional` and the disjoint-property clash.

**Declared before the run: a spec stream.** `score_spec` scores each motif's planted consequence against rustdl on every arm that answers it, whatever the peer verdict:
- classify and `--saturation-only` answer the consequence;
- `consistent` and `realize` answer inconsistency;
- `sat` answers P unsat or inconsistency.

How it scores:
- **`spec-FP`:** a `ctl` consequence rustdl derives. When it comes from an inconsistent KB, it counts unless the case without its motif axioms is explicitly `consistent: false`; a failed, timed-out or malformed recheck, or an absent field, counts it (fail closed), and the result is recorded. Only an explicit `consistent: false` reads as inconsistent anywhere in the stream.
- **`spec-MISSED`:** a missed `ent` consequence. It is a finding only when certified, and `--saturation-only` misses are not scored.
- **What it replaces:** a peer-scored finding only on the same arm and the exact spec witness (`P|Q`, `P` or `KB`), and only when both peers call the KB consistent. The KB is replaced only for an `ent` KB-level motif.
- **The inverse of #640's gate:** no case with a `-0` value or a `[0, 0]` facet may be certified.
- **Residual** (the manager's Fable review of #646): "whatever the peer verdict" has one residual: on a `ctl` case where the peers disagree or fail, an inconsistency rustdl reports from the random part is judged only by rustdl's own motif-free recheck. If that recheck is wrong the same way, a false inconsistency there stays peer-disagree with no finding. Where the peers agree, the peer-scored consistency FP still catches it, since a `ctl` case's KB is never owned by the spec stream.

Measured 2026-11-29 with seed 20261130, N = 500, generator `5e0ed46070a5`, on that pin. The arms were `classify`, `classify --saturation-only`, `consistent`, `realize` and `sat`, on cores 33–34.

**Calibration** (each mutant within 500 cases; MZ5's criterion was fixed after its probe and before its run):

| mutant | fault | detected | first | tier |
|---|---|---:|---|---|
| MZ1 | `PointMultiplicity` counts the zero point once | 28 | case 3 | spec-FP (false unsat under counting) |
| MZ2a | `FloatRange::key_subset` sign-blind | 85 | case 15 | spec-FP (`hasValue(-0) ⊑ hasValue(+0)`) |
| MZ2b | `FloatRange::key_disjoint` sign-blind | 18 | case 11 | exposed only: the missed `Functional` clash always has a `-0`, so the guarantee is withheld |
| MZ3 | the `DisjointDataProperties` literal keys collapse the sign | 10 | case 42 | spec-FP plus the peer-scored consistency FP (a false clash for opposite zeros) |
| MZ5 | `has_signed_zero_split` always false | 23 | – | new certificates on `-0` / `[0, 0]` cases (`z_points`, `z_facet`, `z_oneof_facet`); every answer it certifies is right, so it shows only there |

On its `z_cover/ent` probe, MZ5 is masked by #589's `data_case_split_risk`, which withholds the guarantee as well.

**Control, N = 500: 0 findings.**

| bucket | cases |
|---|---:|
| clean | 277 |
| exposed | 39 |
| peer-disagree | 179 (attributed below) |
| peer-fail | 5: Konclude timed out on 4 and failed on 1; HermiT was ok on all |
| finding | **0** |

- **The spec stream has 0 findings** and 55 exposed `spec-MISSED`:
  - 52 are `z_cover/ent`, the declared residual (one of them, case 184, also cut by the deadline);
  - 3 are deadline cuts (cases 156, 270, 399). Rechecked serially three times each, each derives P unsat with no cut.
- **`zero_certificate_conflicts`: none.** Certified per shape: `z_points` 9 of 86, `z_facet` 5 of 98, `z_oneof_facet` 1 of 98, and every other shape 0. The certified tier is thin by design (#640).
- **The spec overrode peer-scored findings in 36 cases:**
  - **9 × `z_func/ent/double`** (cases 11, 49, 94, 120, 198, 269, 315, 465, 471), where both peers are wrong. They agree the KB is consistent; §4.2's own `Functional` example says inconsistent, and so does rustdl, on every arm. The peer-scored check would have called these consistency FPs.
  - **27 × `z_cover/ent/float`**, where the peers are right. rustdl's declared `z_cover` miss is recorded as a `spec-MISSED` instead of a `pair-MISSED`.

**Peer disagreements (179, all attributed).**
- **142 concern only the motif's P, Q or KB.** The spec stream decides these, and rustdl is spec-correct on every one except the declared `z_cover` misses.
- **37 involve the random part as well.** In 23, rustdl derives nothing beyond both peers, so at worst it has an uncertified miss. In 14 it derives something a peer lacks, and every one is right:
  - 7 are the motif's own consequence (P unsat by counting, which Konclude misses);
  - 7 were adjudicated by hand:
    - 21, 71 and 85: counting in a set too small;
    - 175: `≤2` of a one-value set is ⊤;
    - 448: xsd:boolean is {false, true};
    - 127 and 278, decided by the spec: −0 ≠ +0 by identity, so a Range of {−0} has no value in {0.0, …}, and `Functional` with both zeros is a clash.

  In all 14, rustdl matches HermiT and goes beyond Konclude only. The PR review recomputed this split.

**Instrument fixes found here** (the control was rescored with cached peers after each):
- **`ZERO_SPLIT`** first matched a `-0` facet *bound* as well, and listed 3 correctly certified cases as conflicts. Facets compare by equality, and #640 writes bounds as +0.
- **The first ownership rule matched any witness containing P or Q,** and owned the KB on any KB-level motif. That could hide a real rustdl FP: a random-part inconsistency on a `ctl` case, or an FP on an arm the spec stream did not read. It did not do so in the stored runs, but it misled my first draft of this section. Cases 31 and 91, which I reported as "both peers wrong, rustdl right", are the reverse. Their random part is inconsistent: in case 31, `Functional(d0)` and `d0(a0, 1.5)` meet `C2 ⊑ ∃d0.¬(…)` with `C2(a0)`. The peers say so, and rustdl misses it with an axiom dropped. Both are declared rustdl consistency misses, not overrules. Ownership is now exact (see above), with self-tests and two sabotages.
- **The ownership rewrite at first read `realize`'s JSON wrongly.** It carries no `consistent` field unless the KB is refused, and the rewrite read the absent field as an inconsistency. It also scored `--saturation-only` misses. A smoke run on the 64 probes, which now reproduces the probe table exactly, caught both before the final rescore.

**Not covered.** NaN and INF are not drawn. Nor are zeros in integer or decimal (they have no signed zero), dateTime, or more than one motif per case.

**Uncovered shape** (noted 2026-11-29, after #653 fixed it): the profile has no motif for a −0.0 `DataOneOf` member demanded in an ABox qualified count against a zero-bounded float/double facet used as the property's **Range** (#653's `zf1` / `zf5` / `zf8`, e.g. `Range(d, float[≥0.0])`, `a : ≥1 d.{-0.0}`). Its `z_facet` / `z_oneof_facet` motifs put the zero-bounded facet in a class expression instead (`∃m.[…] ⊑ Q`, a subsumption). A grep of the 500 control cases found the ABox form 0 times. A TBox variant occurred once, by chance in the random part: case 80, `C4 ≡ ∃d1.{-0.0}` with `Range(d1, float(0.0, 1.0])`. Both peers agree that `C4` is unsat, and the case is clean.

**Cost:** about 2.5 core-h of the 3 granted, from the per-case records and the build logs:
- 6 release builds, 1.34 core-h;
- the control, 0.45 with peers, plus three rescoring reruns with cached peers, 0.1;
- five 500-case mutant runs in three rounds, 0.55;
- probes, the probe smoke run and rechecks, about 0.1.

### A data-counting profile: `data_count` (after #645 / #647)

#647 counts an unqualified `≥n d` against `d`'s filters and treats one value demanded on both members of a `DisjointDataProperties` pair as a clash. Its residuals are documented in `docs/known-limitations/disjoint-data-values-and-unqualified-counts.md`. Two more data-counting misses were filed during the review of #648: #650 (a numeric `DataOneOf` is not disjoint from the other numeric datatypes, a certified miss) and #651 (a qualified count whose filler misses the range).

The `data_count` profile (`CountCase`; see `scripts/gen/README.md`) puts one motif in every case:
- unqualified counts, disjoint properties with shared values, and pigeonhole;
- each #647 residual (known-#645), the #650 shapes (known-#650) and the #651 shapes (known-#651).

**Declared before the run:**
- The spec stream scores every motif.
- Known tags are scoped by (shape, form, arm), so a tag cannot mask a regression of what #647 fixed. Only misses are tagged, and the tier is kept.
- The profile never owns a peer-scored FP.

Measured 2026-11-29 with seed 20261201, N = 700, generator `b8a3f5bbcaeb` (bodies first made by `f6762f8ab647` and `897b4cbd2d2d`, byte-identical; see seeds.txt), pin `rustdl-control-0c57c710` (main 0c57c710, sha256 47aa12aefd939c34). The arms were `classify`, `classify --saturation-only`, `consistent`, `realize` and `sat`, on cores 33–34.

**Probes.** One motif-only file per shape, form and variant: 125 files.
- **HermiT** agrees with every label: 119 in `probe-table.txt`, and the 6 ABox forms added later, checked separately.
- **Konclude** misses nearly all counting.
- **rustdl** behaves as the docs and issues say:
  - the `c_unq_*` and `c_disj_*` shapes are decided;
  - every #647 residual misses on its documented arms;
  - `c_r_indirect` misses on classify only;
  - #651 misses on the arms the issue lists;
  - #650's five TBox forms are **certified** misses.
- **One untagged shape:** the float facet `[1.0, 1.0000001]` holds exactly two floats, but rustdl reads it as dense. Its `≥3` is a miss, uncertified (declared), and in none of #645/#650/#651.

**Calibration** (each mutant within 500 cases; base 0c57c710):

| mutant | fault | detected | first | tier |
|---|---|---:|---|---|
| MC1 | `add_unqualified` a no-op | 25 | 29 | 1 finding, 24 exposed |
| MC2a | shared-value integer path never matches | 13 | 30 | exposed only (a disjoint pair sets the flag) |
| MC2b | `shared` never matches | 16 | 50 | exposed only |
| MC3a | integer path matches any two values | 4 | 151 | finding (on `sat` / `consistent`; classify trusts a wedge `Sat` on that control) |
| MC3b | `shared` matches any two values | 35 | 0 | finding |
| MC4 | `disjoint_data_value_risk` always false | **1** | 201 | finding: a known #645 ABox miss promoted to determined |
| MC5 | `add_unqualified` demands n+1 | 48 | 3 | finding |
| MC6 | single-value check takes any finite demand | 23 | 45 | finding (`c_disj_multi` control) |
| MC8 | `DataCountRoles::counts` always false | 32 | 30 | exposed only (classify trusts the wedge) |

Run to run, MC1, MC2a and MC8 move by a few cases: the 5 ms pair budget cuts different cases, and cut cases do not count.

**MC4 is barely calibrated, and I first called it undetectable.** On every probe its effect is masked:
- on pigeonhole, by #589's enumeration-overlap detector;
- on the lang and super ABox forms, by `relies_on_trusted_consistency`.

It shows only in case 201 (`c_r_lang/abox/ent`). There the random part takes the consistency check off the trusted wedge, so the case-split caveat is the only guard; MC4 removes it and the miss becomes a determined "consistent". This reproduced in 3 of 3 serial runs.

**Control, N = 700: 0 findings.**

| bucket | cases |
|---|---:|
| clean | 301 |
| known | 103 (only known residuals) |
| exposed | 36 |
| peer-disagree | 240 (attributed below) |
| peer-fail | 20 (Konclude: 17 timeouts, 3 fails; the motifs are still spec-scored, and none has a finding) |
| finding | **0** |

**Known residuals per tag.** These counts are what the fixes must drive to zero:

| tag | `ent` cases | certified | certifiable `ent` cases | arms (tier) |
|---|---:|---:|---:|---|
| #645 | 128 | 0 | 0 | classify 128 exposed + 1 pre-check, sat 124, realize 38, consistent 32 |
| #650 | 93 | **19** | 19 | classify 19 finding + 74 exposed + 1 pre-check, sat 101, consistent 2, realize 2 |
| #651 | 18 | **1** | 0 | `consistent` 1 case determined "consistent" (q1), classify 12 + 4 pre-check, sat 59, realize 8 |

**The bucket does not show a promotion inside a known tag.** A known miss that becomes certified stays in bucket `known`, so a later run must compare `known.<tag>.certified_cases` (and `detect`), not the bucket. **#650's 19 certified misses are every certifiable `ent` case of it (19 of 19).**

- **#650's 19 certified** misses are its D10 shape: c_xdt f1 5, f2 4, f3 3, f4 5, f5 2.
- **#651's one determined** miss is the q1 ABox form on `consistent`.

**Other misses:**
- The untagged spec-misses are the dense float facet (3 cases, declared) and 9 deadline cuts. Serially, all 9 derive their consequence.
- `label_conflicts` is empty. Its first cut listed 15 `ctl` cases whose random part made the KB inconsistent. An inconsistent KB entails every consequence, so a label cannot be judged there; the check now skips those cases.

**Peer disagreements (240, all attributed).**
- 204 concern only the motif and are decided by the spec stream. In 93 of them rustdl derives the planted consequence that Konclude misses.
- 36 involve the random part. In 27, rustdl derives nothing beyond a peer. In 9 it does: 6 of those are motif consequences (P, Q, A, B), and the other 3 are on random classes. All 3 are right:
  - case 80: `int[1,2] ⊆ {0,1,2}`, so `∃d0.int[1,2] ⊑ C0`;
  - case 96: `≥2 d1` against a one-value range is unsat, so `C0 ⊑ C4`;
  - case 182: `≥3 d0.{1,3}` is unsat.

**Instrument fixes found here** (each before the final scoring, which reran the control and every mutant with cached peers):
- **known tags apply only to `ent` motifs, and for TBox motifs only to motif-class witnesses** (the PR review). The first rule also tagged random-part misses in 7 `ctl` cases and in `ent` cases with an inconsistent random part. Nothing certified was hidden, but the counts were inflated: #645 was 134, #650 94, `known` 107. `retag` recomputes tags from stored records;
- **`c_xdt/f3/ent` now compares one value across datatypes** (double 1.5 against decimal {1.5}). It had changed the value too, so a numeric-comparing fix would still have read it unsat. Its 19 cases were regenerated and rerun;
- the per-class misses of an `ent` inconsistency motif are tagged with its known issue;
- `label_conflict` skips peer-inconsistent KBs;
- ABox forms of the disjoint-pair residuals were added to give MC4 a chance (98 cases regenerated and rerun).

**Regression control for #650 and #651** (on 421eeebe, which contains both fixes; pin `rustdl-fix-421eeebe`, sha256 648580577c6d19ec). All 235 `c_xdt` / `c_qdisj` cases, `ent` and `ctl`, were rerun with cached peers:
- **#650:** 93 of 93 `ent` cases clear, so its 19 certified misses drop to 0.
- **#651:** 17 of 18 clear, so the one determined "consistent" drops to 0.
  - Case 22 (q3 on `sat`) read as a miss in that run but clears in 2 of 2 serial runs: a timing cut.
  - Case 65 (q1 ABox) is still missed on classify and realize. It is signalled (`relies_on_trusted_consistency`), the same trusted-wedge ABox pattern as #647; `consistent` now says inconsistent.
- **No new finding on any of the 235**, `ctl` included, so there is no over-correction.

The cost was about 0.3 core-h of its own 0.6: an incremental release build, 0.25, and the run.

**Not covered.**
- The `sat` arm's case-split note (it is not captured).
- Sub-role disjoint pairs (`singles`' `below`).
- Data-property chains.
- More than one motif per case.

**Cost:** about 3.45 core-h of the 3.5 granted, including the review fixes' 19-case reruns:
- release builds 1.68 (control 0.46, 9 mutants 1.23);
- runs and rescoring 1.65;
- probes 0.1.

## In-repo pure-EL guard (#440, and layer 2)

The `el_guaranteed` net needs Konclude and HermiT, so it never ran in CI, and #435/#436 reached
main through that gap. Two layers now guard the pure-EL claim in CI.

- **Layer 1 (#440)** checks answers. `tests/el_generated_guard.rs` classifies 300 frozen
  `el_guaranteed` cases: all 101 former findings, plus a motif-stratified sample. It compares
  them with the Konclude ∩ HermiT answers. It fails if a case that was certified is no longer
  certified, and there is a floor of 250 certified cases. Reverting #439's range push, its
  `Top` arm, or its trigger lowering turns it red (8, 52 and 11 of 300 cases), and so does
  reverting #114 (93).
- **Layer 2** checks the lowering itself. `owl_dl_saturation::unlowered` records, at 13 call
  sites, every construct the lowering drops, or weakens to `∃r.⊤`, after its fallbacks.
  `certified_unlowered` keeps the records that contradict the fast-path gate. It needs no
  oracle, so it also catches shapes the frozen sample lacks (for example `∃r.⊥`) and drops
  whose answer happens not to change. It does not catch a rule that is emitted but too weak:
  #440's range-push and trigger sabotages stay green under layer 2, and layer 1 catches them.

Measured 2026-11-04. The sweep ran on pin `rustdl-l2-95f94101`, the build before review.
The review change only skips work when no recorder is installed; the sites record the same
when one is. Answer identity and wall were re-measured on the final build:

| population | certified (classify / realize) | drops under certification |
|---|---|---|
| tracked `.ofn` fixtures (CI) | 113 / 100 of 261 | 0 |
| frozen `el_guaranteed` sample (CI) | 300 / 300 | 0 |
| full `el_guaranteed` set, N = 1000 | 998 / 998 | 0 |
| curated (`ontologies/real`, `external`) | 4 / 4 of 21 | 0 |
| ORE pool, 1920 files | 926 / 900 of 1863 read | 0 |

ORE exclusions: 46 files over 100 MB were skipped. 11 were rejected by the front end: 8 do
not parse, and 3 stopped at about 6 GB peak RSS under the 8 GB per-job limit.

**Found while surveying: `⊤ ⊑ ∃r.B` loses the `∃`.** The `Top`-LHS arm of
`lower_sub_class_of` keeps only the atomic conjuncts. So `⊤ ⊑ ∃r.B` with `∃r.B ⊑ X` misses
`X ≡ ⊤` under `completeness_guaranteed: true`. Konclude and HermiT agree on four reproducers.
Site `top-lhs-nonatomic` records it, and a test pins that the guard reports it. It reaches no
certified file in the populations above: the generator never plants a ⊤-LHS GCI, and the ORE
pool has none that is certified. An issue draft went to the manager; no fix is in this
change.

**Fixed (#444, #445).** A non-atomic `⊤ ⊑ D` now lowers as `K⊤ ⊑ D` for a shared ⊤ key
`K⊤`, and `seed` broadcasts every `⊤ ⊑ C` (and `K⊤`) to every class id, not only the user
classes. The site `top-lhs-nonatomic` is retired; the end-to-end "a certified drop is
reported" check now uses `A ⊑ ∃r.⊥` with `RUSTDL_EL_BOT_FILLER=0`
(`el_unlowered_guard_bot_filler_off.rs`, and the CLI's `reports_a_certified_drop`). The
`el_top` generator profile plants ⊤-LHS GCIs, so the off-CI net now covers the shape.

## Route-pair laws (#363 package E, stateful half)

`scripts/gen/routes.py` asks the same question by different routes and checks that the
semantic answer (`consistent`, the unsat set, the closure) does not depend on the route. It runs
over the 4000 generated cases (the default control, `el_only`, `data_heavy`, `el_guaranteed`),
whose cached Konclude ∩ HermiT oracle breaks ties. A law compares two runs only when neither
gave up; R4 is the exception and skips only if the full run gave up. A run gave up if any of
these holds: `incomplete`, `consistency_undetermined`, `derived_same_undecided`, prep,
conversion or parse timed out, or the run was killed at the 30 s cap. Plan:
`notes/plans/2026-11-03-363-package-e-stateful.md` (v2, Fable-reviewed).

Measured 2026-11-03 on a5a2e063, cores 92–94. R1–R3 use `--pair-timeout-ms 1000` on both
sides.

| law | route pair | compared | held | budget-cut | violations |
|---|---|---:|---:|---:|---:|
| R1 | `RAYON_NUM_THREADS` 1 vs 8 (one core) | 3984 | 3984 | 16 | 0 |
| R2 (a) | default vs `HYPERTABLEAU_TRUST_SAT=0` | 3959 | 3950 | 41 | 0 |
| R2 (b) | default vs `HYPERTABLEAU=0` | 3926 | 3898 | 74 | 0 |
| R3.1 | cold CLI vs warm Python (one process, 4000 ontologies) | 3984 | 3984 | 16 | 0 |
| R3.2 | warm in order vs warm shuffled | 3985 | 3985 | 15 | 0 |
| R3.3 | `is_subclass` vs `direct_subsumers` + `equivalent_classes` | 4000 (also on the 15 given-up runs) | 3999 | – | **1, reproduced (below)** |
| R4 | `--global-timeout-ms` 1, 5, 25 and `--pair-timeout-ms 1` vs full | 3984 each | 3984 each | 16 | 0 |
| R5.1 | a must-leave-PureEl token, yet `# fragment: pure-EL` | 2721 | 2721 | – | 0 |
| R5.2 | an `el_guaranteed` case reports PureEl | 1000 | 998 | – | 2: the pre-declared #108 exit (now `has_uncovered_chain_range`, #840) |
| R5.3 | text output vs JSON output | 3984 | 3984 | 16 | 0 |

**R2 is not "default ⊆ reference".** R2.3, the FP check, runs on every completed run, given-up
runs included, because a cut that publishes a wrong answer is exactly what makes a run
`incomplete`. It finds 0 FPs on main. All 37 differences in R2 were adjudicated against the
oracle, and none is an FP on either route:
- 14: the reference recovers an oracle-confirmed entailment the default misses. The default
  reports `completeness_guaranteed: false` on all of them, so these are its declared exposure.
- 3: the no-wedge route misses what the default finds.
- 6: no oracle.
- 14: the difference is only on classes the oracle excludes (unsat or Thing-equivalent).

**R4 found a non-monotonic budget, and it is explained.** On `data_heavy` case 422, a
`--pair-timeout-ms 1` run derives `C4 ⊑ C6` and `C2 ⊑ C6`, which the 1000 ms run misses.
- The oracle confirms both pairs.
- The 1000 ms run reports 34 trusted Sat refutations, and `TRUST_SAT=0` recovers the pairs.
- So the longer budget lets the wedge reach a `Sat` that is trusted and wrong, while the 1 ms
  cut falls through to the tableau.

This is the documented `trust_sat` exposure, not a finding.

**R3.3: a reproduced contradiction on an incomplete classification (issue draft sent to the
manager).** On default case 812, at `per_pair_timeout_ms=1000` and `global_timeout_ms=25000`,
one Python `Classification` object contradicts itself:
- `direct_subsumers` gives `C1 ⊑ C7` and `C7 ⊑ C0`, yet `is_subclass(C1, C0)` is false;
  `C4` behaves the same.
- The oracle confirms `C1 ⊑ C0`, so the answer is still sound: it misses a subsumption its own
  direct relation implies.
- It reproduced in both warm passes, then 5 of 5 times in isolation at those settings (11 cut
  pairs each time).
- My first attempts at 1–100 ms per pair, or with global budgets of 20 ms to 3 s, did not
  reproduce it. They never used the observed settings, so they are not evidence against it.

The mechanism is in the code. `direct_subsumers` is the Hasse reduction of the subsumption
matrix, and `is_subclass` reads the matrix itself. A cut that records `C1 ⊑ C0` as not subsumed,
while both legs were decided, leaves the matrix non-transitive. The CLI's
`direct_subsumptions` is the same reduction, so a consumer closing it gets the (true) pair that
`is_subclass` denies.

**Mutants.** Two new mutants are in `scripts/mutants/`. Both are detected, as pre-declared. On
500 cases (125 per set):
- **ME1** (a cut per-pair probe published as subsumed) was caught in **8 cases**:
  - by R4.1, as an FP under a cut that the oracle refutes (4 cases at `--pair-timeout-ms 1`,
    1 at `--global-timeout-ms 25`);
  - by R2.3, as an oracle-refuted FP on the reference routes (3 on refA, 26 findings on refB).
- **ME2** (a process-global saturation memo keyed by class count) was caught by the warm route
  in **97 cases**: R3.2 on all 97, R3.1 on 48, R3.3 on 7.
  - The memo is written only by `saturate()`. Warm detection relies on a call that takes that
    path: prep, or the interleaved `is_consistent`.
  - Only the cold `full` CLI route was run on ME2. Its answers are identical to main's on all
    500, as expected for one ontology per process. R1, R2, R4 and R5 were not run on ME2.
  - ME2 is the third version. Two earlier versions were also measured on these 500 cases and
    detected by nothing, so they were replaced:
    - the first cached the told tables, which do not decide the hierarchy;
    - the second memoised only `saturate()`, which a classify with a global budget bypasses.

**Limits.**
- R1 compares 1 and 8 threads on one core. It tests interleavings, not real parallel speed, and
  no thread mutant was built: a planted race cannot be made to fire on purpose.
- The warm route covers what the Python API exposes: `classify`, `Classification` queries and
  an interleaved `is_consistent`. In the measured run, `is_subclass_of` was left out of the
  interleave because it ran no inconsistency guard and did not finish on an inconsistent KB
  (default case 438). #442 (#428) made it error on an inconsistent KB that its guard detects,
  but case 438 is TBox-only (no individuals), so the pre-checks miss its inconsistency and the
  lazy check has no seed, and `is_subclass_of` still does not finish there: measured on
  0df06f64, more than 150 s, shrunk to 8 axioms, and drafted as a #428 residual. The driver now
  calls `is_subclass_of` only when `is_consistent` returns True, which skips exactly the
  inconsistent cases; it is ungated once that residual is fixed.
  Classify in the warm route uses a 25 s global budget, standing in for the CLI's 30 s kill.
- R5.1's predictor is token-based. Degenerate `ObjectUnionOf(:C :C)` is excluded: it is the only
  predictor token in 4 control cases, 3 of which report pure-EL. `ObjectComplementOf` (neg-to-⊥)
  is not a predictor. The gate correctly admits both.
- R4.2 accepts a cut flagged only by `consistency_undetermined`. In three `--global-timeout-ms 1`
  runs (default 242 and 1766, `data_heavy` 354), an inconsistent KB comes back
  `consistent: true`, `incomplete: false`, with a hierarchy, and that flag is set. This is
  permitted by the plan: the flag is the give-up signal for that case. The opposite shape (an
  unflagged consistency claim under a cut) is R4.4's, below.
- The warm give-up set lacks `parse_timed_out`, because the Python `Classification` does not
  expose it.

### The give-up contract: R4.4 and R6 (#466, #462)

Two defects stayed invisible to the laws above. They come from the same contract: a run that
gives up has to say so in the field meant for it.
- **#466:** a cut run said `consistent: true` with `consistency_undetermined: false` on an
  inconsistent KB. It set `incomplete: true`, and that was enough for R4.2, which any flag
  satisfies.
- **#462:** a tableau `NoVerdict` printed a bare `unknown` instead of the command's JSON. Its
  signal was later split by budget: under #462 option (i), `no_verdict` (`classify`:
  `no_verdict_pairs`) means only that a probe with no deadline ended in `NoVerdict`. A
  budgeted `NoVerdict` is a depth cut and sets only `incomplete`.
- **#475** latches a saturation stall (the iteration cap in `saturate_loop`, not its deadline
  exits). A budgeted probe whose saturation stalled now sets the field too; a real
  decision-depth cut stays a cut. The laws below are in their #475 form; R6.3's and R6.6's
  earlier form is recorded with the 9cbf2b55 measurement.

Plan: `notes/plans/2026-11-05-363-giveup-contract-laws.md` (Fable: go with changes, all
taken).

**The laws.**
- **R4.4 (#466).** For each cut route, a claim of `consistent: true` with
  `consistency_undetermined: false` must agree with full.
  - If full says inconsistent, it is a violation, whatever `incomplete` says. It is info if
    the oracle says consistent.
  - If full is undetermined (or timed out) and the oracle says inconsistent, it is a violation.
  - If full makes the same claim on an oracle-inconsistent KB, it is info, "shared pre-check
    miss": the cut did not cause it. Only a5a2e063 had such a case (1283). On main, rustdl
    decides that case inconsistent, so this arm fires only in the self-test.
  - If full is undetermined and there is no oracle, it is info: there is no reference.
- **R6.1, format.** Every forced route prints the command's JSON. A run killed at the cap is
  counted separately as a timeout, not as a violation.
- **R6.2, one signal.** The field is set ⇔ #449's note ("likely a reasoner bug") is on stderr.
  When the field is set, the run exits 3 and sets `incomplete`.
- **R6.3, a stall is reported at any budget (#475).** Under the forced stall:
  - `nv_budget` sets the field ⇔ `nv_free` does on the same case (same engine, same stall);
  - a budgeted `nv_cons` (the wedge's bounded fall-through) sets it ⇔ it gave up;
  - a decided `nv_cons` never sets it.

  Before #475 the law was option (i): a budgeted probe never sets the field. That is the form
  the 9cbf2b55 measurement below checked.
- **R6.4, a stall cut is sound.** On an oracle-consistent KB, a forced route publishes no FP
  and never says `consistent: false`.
- **R6.5, a natural stall.** The field set on an unforced route (`cons`, or any budgeted
  classify route) is a finding (the #437 kind).
- **R6.6, a depth cut is never the signal (#475).** On the `dcut` route, a run whose stderr
  shows the search-depth limit has the field at 0 and no note. It is unresolved when the cut is
  not reached.

**New routes.** All run with `RAYON_NUM_THREADS=1`. The forced stall is
`RUSTDL_TABLEAU_SATURATE_ITERS=1`.

Since #562, the cap's default (the variable unset, `0` or not a number) counts only the passes
that create, merge, prune or re-parent nodes. A pass that only adds labels and edges is free,
so propagation against the scan order (`E ⊑ ∀r⁻.E` climbing a chain about 2,000 deep) no longer
stalls. A positive value set in the environment counts every pass, as before. The forced
stall therefore still fires, and `=4096` restores the old default exactly. An R6.5 natural
stall at the default is now a node-making livelock (the #437 kind), not deep label propagation.

| route | command | stall | wedge |
|---|---|---|---|
| `nv_free` | `classify --json --pair-timeout-ms 0` | forced | off |
| `nv_free_n2` | the same with `--n2-classify` | forced | off |
| `nv_budget` | `classify --json --pair-timeout-ms 1000` | forced | off |
| `cons` | `consistent --json`, `RUSTDL_TRACE=1` | – | on |
| `nv_cons` | `consistent --json`, `RUSTDL_TRACE=1` | forced | on |
| `dcut` (#475) | `classify --json --pair-timeout-ms 20000` | – | on |

`dcut` is for R6.6. Run it on `scripts/gen/fixtures/depthcut/` as well: the 280-union there
needs 280 decision levels, past the 256 limit.

- **Why the forced classify routes run with the wedge off.** The stall knob is read only by
  the main tableau's `search.rs`. With the wedge on, plain classify's wedge answers the
  generated cases before that search runs.
  - On the 12 smoke cases, measured again on 9cbf2b55: `nv_free` reached the stall on 0 cases
    with the wedge on and on 7 with it off.
  - `--n2-classify` reached it on the same 7, with identical no-verdict counts either way, so
    the wedge setting makes no difference to `nv_free_n2`.
- **Why `nv_cons` keeps the wedge on.** The route R6.3 must watch is the wedge's
  `Stalled` → bounded tableau fall-through, and it exists only with the wedge on.
- Each `consistent` run is classified by its trace line:
  - "wedge Stalled — bounded tableau fall-through": budgeted;
  - any other wedge or saturation verdict, or the ABox pre-check or `abox_check` finding an
    inconsistency: decided;
  - no line: deadline-free (a TBox-only KB takes `decide_consistency(None)`).
- The measured run's classifier did not yet know the two pre-check lines. Its deadline-free
  bucket therefore also holds runs that the ABox pre-check decided: in Fable's review, 9 of 12
  sampled inconsistent runs from that bucket were pre-check runs. No outcome changes, because
  the field cannot be set on a pre-check path.

**Measured 2026-11-06.** The arms ran in parallel, one core each, at a host load of about 12.

| arm | binary | core(s) | routes |
|---|---|---|---|
| A | 9cbf2b55 (main) | 92–93 | full, the four cuts, all five new routes |
| B | 364b88ab (pre-#462) | 94 | full and the five new routes |
| C | S10 (9cbf2b55 with #471's review fix 1 reverted) | 95 | full, `cons`, `nv_cons` |

On A (main), 0 violations:

| law | compared | held | info / timeout | violations |
|---|---:|---:|---:|---:|
| R4.4 `cut_g1` | 2729 | 2729 | – | 0 |
| R4.4 `cut_g5` | 2727 | 2727 | – | 0 |
| R4.4 `cut_g25` | 2965 | 2965 | – | 0 |
| R4.4 `cut_p1` | 3723 | 3723 | – | 0 |
| R6.1 | 20000 | 19999 | 1 timeout | 0 |
| R6.2 | 19999 | 19999 | – | 0 |
| R6.3 | 8690 | 8690 | – | 0 |
| R6.4 | 14803 | 14803 | – | 0 |
| R6.5 | 4000 | 4000 | – | 0 |

R4.4 compares only the runs where the cut claims determined consistency. R6.4 compares only
oracle-consistent KBs. R1–R5 were not re-run.

**Reach on A.**
- The field is set on:
  - `nv_free`: 2454 of 4000 cases;
  - `nv_free_n2`: 2476 of 3999 (plus 1 timeout);
  - `nv_cons`: 1223 of 4000, every one deadline-free, so that is correct.
- `nv_budget` never sets it (R6.3).
- `consistent` probes by trace: 2337 decided, 1655 deadline-free (including the pre-check
  runs; see above), **8 budgeted**.
  - The 8 are default cases 181, 321, 939, 1269, 1646, 1747, 1942 and 1998. They are budgeted
    on both `cons` and `nv_cons`, because the wedge stalls on them without being forced.
  - The unforced `cons` route never set the field (R6.5: 0) and never timed out.

**Positives, declared in advance; each fired.**
- **R4.4, offline on the stored records of the R1–R5 run.**
  - Before #470: a5a2e063 had 26 violations over 10 cases; 0df06f64 had 25 over 11 cases.
  - After #470: 364b88ab (`f462-main`) and the #471 branch had 0 each.
  - R4.2 had passed all 26 hits on a5a2e063 and 24 of the 25 on 0df06f64, because each one
    set `incomplete`. The remaining one is the case-85 candidate (0df06f64, `cut_p1`, no flag
    at all), which R4.2 also catches.
  - Case 438 fires through the oracle arm: full is undetermined there.
- **R4.4, reproB (the #466 reproducer, by hand).** It ran with `RUSTDL_HYPERTABLEAU=0`, the cut
  being `RUSTDL_MAX_NODES=2`.
  - On 0df06f64, the cut says `consistent: true` with `consistency_undetermined: false`, and
    full says inconsistent (4 unsat): a violation.
  - On 9cbf2b55, the cut sets `consistency_undetermined`.
  - The planned `--extra-case` flag was dropped. The offline positive replaced it.
- **R6 on B (pre-#462): 6162 violations over 2492 cases.**
  - R6.1: 4931, the bare `unknown` on `nv_free` (2454) and `nv_free_n2` (2477).
  - R6.2: 1231, the note without the field (the field did not exist yet). This is A's 1223
    deadline-free probes plus the 8 budgeted ones.
- **R6.3 on C (S10): 8 violations.**
  - These are exactly the 8 budgeted probes. All 8 reproduced serially on core 92: S10 sets
    `no_verdict: true` with the note, and main does not.
  - So the generated sets do reach S10's route, on 8 of 4000 cases.
- **R6.4: covered by the self-test only.** No env mutant turns a stall into a definite answer.

**One-arm timeouts, rechecked serially on core 92 (120 s cap).** None reproduced:
- A's `nv_free_n2` timeout (case 1897): 0.9–1.4 s, exit 3, 87 no-verdict pairs.
- A's `full` timeout (case 1898): 0.3–1.5 s wall. Fable re-ran it 3 times on core 93 at
  0.05 CPU-s each.
- B's `nv_free` timeout (case 1368): 0.5–0.6 s.

Host load does not plausibly turn a run of about one second into a 30 s timeout. So these 3
(out of about 76,000 runs) are recorded as unexplained, unreproduced one-sided timeouts, not as
load artefacts. They do not affect any law: each counts as a timeout or a budget cut on one
case. A hang of the #460 kind was a candidate cause. On 2026-11-06 none of the three recurred in
120 reruns (60 serial, 60 with 6 copies per core), on main 3d0fb8b0 or on the arms' own
pre-#472 pins. Since the old pins do not hang either, the reruns attribute nothing to #472; the
three stay unexplained and unreproduced. The other 9 `full` timeouts (cases 321, 438,
812, 939, 1269, 1475, 1646, 1747 and 1998) are the same on every tag, the stored ones included.

**Limits.**
- The stall knob reaches only `search.rs`. The wedge, the EL fast path and the pre-checks
  bypass it. So R6 tests how the main tableau's `NoVerdict` reaches the output, at 61% case
  reach on classify. It does not test a `NoVerdict` inside the wedge.
- S10's route is reached by 8 default cases, and only where the wedge stalls without being
  forced. `RUSTDL_CONSISTENCY_FALLBACK_MS=1` does not widen it.
  - The check ran 6 cases the wedge decides plus 2 of the 8, on main and on S10.
  - The lever sent 2 of the 6 into the fall-through, and one of those only on main.
  - S10 fired on neither. It still fired on the 2 natural cases.
- R6 tests the `classify` and `consistent` commands only. The other query commands are not
  covered.
- Some arms have self-test positives only:
  - R6.4;
  - R6.3's classify arm (`nv_budget` and the unforced routes);
  - R6.2's "field without the note" arm and its "field without exit 3 or `incomplete`" arm;
  - R4.4's two info arms.

  The arms with engine positives are R6.1, R6.2's "note without the field", R6.3 on `nv_cons`,
  and both of R4.4's violation arms.
- R6.5 is effective on `cons` alone: classify's 5 ms default pair budget makes a natural
  `NoVerdict` a depth cut, which R6.3 covered instead. Since #475, R6.6 covers depth cuts.

### #475: the stall latch, measured 2026-11-06

Plan: `notes/plans/2026-11-06-475-saturation-stall-latch.md` (Fable: go with changes, all
taken).

**R6 on the generated net plus `fixtures/depthcut`.**
- Arms: branch 9e667fa3 (#475 with main c06763b2 merged) on cores 93–94, against main
  c06763b2 on core 92.
- Routes: `full`, the five `nv_*` / `cons` routes, and `dcut`.
- Pin check, a forced stall with the wedge off at a 20 s pair budget: main exits 0 with the
  depth-limit line; the branch exits 3 with `no_verdict_pairs` 3 and the note.

| law | main c06763b2 | branch |
|---|---|---|
| R6.1 | 20004 held, 1 timeout | the same |
| R6.2 | 20004 held | the same |
| R6.3 (#475 form) | **2460 violations**, 3987 held | **6447 held, 0 violations** |
| R6.4 | 14804 held | the same |
| R6.5 | 4001 held | the same |
| R6.6 | 4 held, 3992 unresolved | the same |

- R6.3 on main is the declared positive: there, the forced stall reads as a depth cut
  (`nv_budget` 0 where `nv_free` is set).
- `detect` (control = branch, mutant = main): 2455 detecting cases, all R6.3, and no other law
  differs.
- R6.6 resolves on the same 4 cases on both arms: the fixture and default 337, 745 and 1441.
  Each shows the depth-limit line with the field at 0 and no note.
- The timeouts are the same on both arms:
  - `full` and `dcut` on default 438, 939, 1646 and 1998, and `dcut` on 1269;
  - `nv_free_n2` on the fixture (deadline-free over 280 levels, expected). This one is R6.1's
    single timeout.

**The 1,920 ORE files, two arms.**
- Arms: main 3f85ee41 against the branch with 3f85ee41 merged (f977401d).
- Run: default `classify --json`, one thread, a 60 s CPU cap, through the harness, on 10 cores.
  Each core ran both arms on its chunk.
- Instrument proof, run first: a forced-stall smoke on 24 files through the same harness and
  extractor. The branch set the field on 9 files; main set it on none.

Results:
- `no_verdict_pairs` is 0, and the note is absent, on all 1920 files on both arms. There is no
  natural stall.
- On the 1783 files both arms finished:
  - exit code and depth caps are identical;
  - CPU is 6348 s on main and 6401 s on the branch (+0.8%);
  - content is identical except ore_ont_12698. That file is budget-truncated: 3 serial reps per
    arm gave 6 distinct closures, so it varies within each arm.
- The 3 caps hit by one arm only (16008, 3524, 8194) each need 58–66 CPU-s. At a 180 s cap,
  serially, both arms finish them with identical content.
- 134 files hit the cap on both arms. 21 have no JSON on both arms, with identical codes:
  8 parse errors, and 13 that fail a 10 GB allocation under the 8 GB limit.
- No file reaches the depth limit at the default 5 ms pair budget. So the sweep cannot show that
  a depth cut stays a cut; that rests on R6.6 and on the runs below.

**PMD core and the five depth-capped ORE files, at 1000 ms.**
- Arms: main a29a7bc5 against the branch, 3 interleaved reps per arm on one core, by CPU time.
- PMD core is also run at the default budget.

| input | depth-capped probes | CPU s, median of 3: main / branch | outcome |
|---|---:|---|---|
| PMD core, default | 0 | 22.2 / 21.0 | identical on both arms |
| PMD core, 1000 ms | 9 | 20.0 / 18.1 | identical |
| 15514 | 4 | 0.9 / 0.9 | identical |
| 185 | 5 | 0.9 / 0.9 | identical |
| 6934 | 0 | 5.4 / 5.5 | identical |
| 778 | 2174 | 262.6 / 264.2 | identical |
| 9890 | 267 | 75.2 / 74.9 | identical; one main rep had 266 + 1 deadline cut |

The rep ranges overlap on every input: PMD at the default is 21.6–24.0 on main and 20.5–24.1 on
the branch; at 1000 ms it is 19.7–24.1 and 17.2–22.0. The CPU differences are noise, not a
speed-up.

- On every input: `no_verdict_pairs` is 0, there is no note, and the exit code and content
  match.
- Depth caps are unchanged: the depth cut stays a cut.

## Per-query laws: `subclass`, `sat` and `explain` on the generated net (#363 R7)

`scripts/gen/perquery.py` asks every ordered pair and every class of the 4000 generated cases
through the per-query commands. Each answer is checked against the same binary's `classify` and
the cached Konclude ∩ HermiT oracle. The oracle answers only where both peers agree, so a
refuted pair is definite. Plan: `notes/plans/2026-11-06-363-r7-per-query-surface.md` (Fable: go
with changes, all taken).

**Why.** Three defects lived on this surface while the classify nets were green:
- **#76:** an FP;
- **#460:** a hang on a consistent KB that classify answers in 0.25 s;
- **#457:** a hang, and silent answers, on an inconsistent TBox-only KB.

None of them was in a law before. #460 and #457 were found only when other routes stalled.

**How R7 relates to the existing gates.** It extends them; it does not duplicate them.
- **`per_pair_fp_gate.rs`** audits the per-pair tableau by proxy, `classify` under
  `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`, on 4 curated ontologies. That proxy is R7's `vr`
  route, run on 4000 shapes. #478 added the gate's live control, `per_pair_fp_gate_synthetic.rs`.
- **`cross-command-laws.py`** runs the same commands on the curated corpus, sampled, against
  Konclude with HermiT on demand, with R1/R2 as ratchets. R7 reuses its operand readers.
  Because the generated oracle is definite, R7's FP laws are hard.

**What runs, per case:**
- `full` classify (`--pair-timeout-ms 1000`) and `vr` (the same plus `VERIFY_REFUTATIONS`);
- `subclass` on every ordered pair, and `sat` on every class;
- `explain` on 3 seeded pairs: a classify positive when there is one, a negative, a random
  pair. On an extra case it runs on every pair.

All calls run single-threaded on one core. Per-query calls are capped at 10 s of CPU, with a
60 s wall backstop. After a command's first capped call on a case, its remaining calls there
are skipped as "after-hang".

**The laws.**
- **R7.0:** R2.3's oracle FP check on `vr`, with `full` as the contrast.
- **R7.0c:** `vr` = `full` on the EL sets, where the flag is inert.
- **R7.1, FP:** `subclass`/`explain` = yes where the oracle refutes. Hard.
- **R7.2, false unsat:** `sat` = unsat where the oracle has the class satisfiable. Hard.
- **R7.3, agreement with classify.** Classify implies A ⊑ B when the pair is in its closure,
  A is classify-unsat, or B is classify-Thing-equivalent.
  - Direction 1: classify implies it and the command says no. A violation; classify's rows
    are sound under a cut.
  - Direction 2: the command finds it and classify lacks it. The oracle decides. When confirmed,
    it is a violation (D10) only if classify had no give-up and `completeness_guaranteed`;
    otherwise info.
- **R7.4:** `explain` = `subclass` on the same pair.
- **R7.5, an oracle-inconsistent KB:**
  - a wrong answer (`sat` = sat, `subclass` = no) is hard;
  - a silent answer (correct, exit 0, no undetermined warning) is "known #457" on a TBox-only
    KB, and a violation otherwise;
    since #457 residual 2 (A″), a tableau-answered query there errors instead, so "known #457"
    is in effect the light-route gap (told, saturation or query-wedge answers). On the 39
    known cases the A″ pin left 1418 of the 1622 (204 became `Inconsistent`: 152 `sat`,
    49 `subclass`, 3 `explain`), with 0 violations on 1350 TBox-only cases; its new
    `Inconsistent` errors on cases 214 and 1281 (no oracle verdict) are correct by hand;
  - an answer with the warning, or the `Inconsistent` error, is ok.
  - "TBox-only" means no assertions and no nominals. A bare `Declaration(NamedIndividual)` is
    TBox-only: the guard reports `has_individuals=false` there.
- **R7.6:** capped calls, rechecked serially at 120 s of CPU.
- **R7.7:** misses (a measurement): `subclass` no or `sat` sat where the oracle entails.

**Measured 2026-11-06** on main 3d0fb8b0. Arm A ran on cores 92–93, and arm M on 94–95 under
`RUSTDL_MAX_TRIAL_MERGE=0` and `RUSTDL_MAX_CHOICE_POINT=0` (#76's sabotage). Host load was
about 11.
- **Main has moved since.** a019289e (#477) is search-identical by proof. b6ed041d (#479) is
  not, and it changes R7.6's results; it is covered below.
- **Volume:** 4001 cases (4000 plus `maxmerge_fp.ofn`): 185,600 `subclass`, 28,145 `sat` and
  10,977 `explain` calls per arm.
- **Cost:** A took 1.69 CPU-h. Wall time was about 4.75 h per arm, because the 3 s per-query
  wedge deadline and the classify cap are wall-clock.

| law | A: held | A: violations | M: violations | not compared, and why (A) |
|---|---:|---:|---:|---|
| R7.0 `vr` | 3927 | 0 | 1 (`maxmerge_fp`) | 67 no oracle, 7 classify timeouts |
| R7.0 `full` | 3927 | 0 | 0 | the same |
| R7.0c | 1499 | 0 | 0 | 1 classify give-up |
| R7.1 | 35006 | 0 | 2 (`maxmerge_fp`: `subclass`, `explain`) | 7 capped, 1 SIGSEGV (below) |
| R7.2 | 2608 | 0 | 0 | 4 capped |
| R7.3 | 211539 | 0 | 0 | 99 info (classify misses), 18 with no oracle |
| R7.4 | 10968 | 0 | 0 | 9 with an unknown side |
| R7.5 | 9093 | 0 | 0 | 1622 known #457 (39 cases); 1879 `Inconsistent` errors on 33 cases with no oracle |
| R7.7 | 172335 | 0 misses | 0 misses | – |

**On main, the per-query surface had no FP, no false unsat and no disagreement with classify
on 4000 shapes.** It also had no miss against the oracle.
- The 99 R7.3 infos are oracle-confirmed pairs that `subclass` finds and classify lacks. In
  each, classify did not claim completeness.
- All 1622 R7.5 silent answers are on TBox-only inconsistent KBs: #457. That classification
  was made after the run, not declared in advance.
  - The first laws pass scored 850 of these answers as violations ("silent answer on a KB with
    individuals"), on 21 of the 39 cases.
  - Those cases' individuals are declared but never used: no assertion and no nominal. The
    guard sees no individuals there (`has_individuals=false`), which is #457's shape.
  - They were reclassified in 930fe6f2 (`tbox_only` ignores a bare `Declaration`); the laws
    recompute it from the case file.
  - This is the attribution the plan required for silent answers with individuals. It was not a
    pre-declared carve-out.

**Positives, declared in advance; each fired.**
- **P1, the #76 sabotage on the generated cases: 0 cases.** As declared, I report that the
  generated profiles do not produce #76's shape, and I did not pad the sets.
- **P2, `maxmerge_fp.ofn` as an extra case.** Konclude and HermiT agree that `A ⊑ I` is not
  entailed.
  - In M: R7.1 fires on `subclass A I` and `explain A I`, and R7.0 fires on `vr`. `full`
    classify stays blind: that is #76's blindness, and the reason for the gate's proxy.
  - In A: nothing fires.
- **P3:** case 438 lands as "known #457" (silent `sat` = unsat).
- **P4, case 1911 (#460):** it reaches the cap once per command on the pre-#472 pin 0df06f64,
  and the after-hang skip engages. It never reaches the cap on A. This is also the behavioural
  check that tells the two pins apart: both print `0.4.42`.

**R7.6: per-query hangs, rechecked serially at 120 s of CPU on core 92.**
- All 11 of A's capped calls were rechecked (`recheck-r7-A.txt`).
- In M, only the 5 capped calls on M-only cases were rechecked, under M's env (`hang3.jsonl`).
  M's other 11 capped calls are on cases that hang in A too, so the full M recheck was stopped
  (with the manager's OK).
- P4's serial recheck of case 1911 on 0df06f64 was not run: the smoke cap and the skip are its
  evidence.

| case | KB (oracle) | classify | per-query, 120 s serial | verdict |
|---|---|---|---|---|
| data_heavy 306 | consistent; nominals and an assertion | 0.024 s, no give-up | hangs on 0df06f64 and 3d0fb8b0; **0.02 s on b6ed041d** | fixed by #479 (nominal-disjunction wait) |
| default 1349 | consistent; no nominals or assertions | 0.06 s, no give-up | **hangs on all three**, including b6ed041d | **finding:** shrunk to 2 axioms, filed as #485 |
| default 939, 1646 | consistent | classify times out too (30 s) | hangs | shared hardness, not a per-query defect |
| default 213, 1706 | consistent | 213: 1.85 s, `incomplete` and `consistency_undetermined` in both arms; 1706: 0.06 s in A, 3.4 s and `incomplete` in M | hangs only in M; ≤ 0.11 s CPU in A | the sabotage's own blowup |

Case 1349's reproducer:
`C0 ≡ ≤0 r1.¬C5`, `C5 ≡ ∃r0.(=2 r1.C2)`.
- `sat C5` runs past 125 s on main and on 0df06f64.
- Classify decides it only by trusting the wedge's Sat: with `TRUST_SAT=0` or the wedge off,
  it reports `incomplete: true`.

**Noise and its accounting.**
- **One-arm unknowns between A and M: 125.** All but one are M's capped calls on cases 213
  and 1706 and the after-hang skips that follow them.
- **The other one** is a single A call on default case 1807 that died with SIGSEGV after 3 ms.
  The kernel logged the fault inside `ld-linux-x86-64.so.2`, before `main`. It ran clean 20 of
  20 times serially, so it is recorded as a process-start artefact. The kernel line and the
  rerun exit codes are in `work-363-gen/r7/segv-1807.txt`.
- **A test build overlapped M.** An unrelated one-file test build ran at nice 19 on core 95
  from 03:58 to about 04:05 UTC, overlapping arm M. No M-only cap fell in that window.

**Limits.**
- R7 covers `subclass`, `sat` and `explain`. `instance`, `realize`, `individuals`, `disjoint`
  and the `*-expr` commands are not covered (a possible R7b).
- `explain` is sampled: 3 pairs per case.
- With a 10 s CPU cap per call, a slow but finite query counts as capped. Each one is rechecked
  at 120 s.
- The skip after a hang leaves a command's later calls unexamined on that case: 182 calls in
  A, all on the 4 capped cases.
- P1 shows the #76 shape is absent from the generated profiles. R7's engine positive for #76 is
  the extra case alone.

## Per-query census on real ontologies (2026-11-11)

A one-off measurement, not a gate: the per-query commands on real ontologies against classify,
HermiT and Konclude. Plan: `notes/plans/2026-11-07-perquery-census-real.md` (Fable: go with
changes, all taken). It was run to find #498-kind false positives before users do. #498 was a
main-tableau defect over the ABox that the classify nets could not see, and it lived on main
for 8 days.

**Instrument.** A local copy of `cross-command-laws.py` with these additions:
- **R8:** wedge-off `consistent` (the main tableau over the ABox, the per-query route) against
  default `consistent` and classify.
- **R1e:** `explain` positives against the classify closure.
- **R3q:** a per-query "inconsistent" on a consistent KB.
- **R9 / R10:** `individuals` different pairs and derived memberships, checked by the oracles.
- **Sampling:** every pair on files with ≤ 12 classes, and a nominal-biased sample elsewhere.
- **Adjudication:** HermiT per claim (`-k`, `-S`, or the file plus the claim's negation) and
  Konclude, whatever classify's flags.
- **Caps:** classify 300 s; 30 s per call.

**Instrument proof (F0, declared in advance):**
- c5e and q5 (#498) give 80 HermiT- and Konclude-refuted FPs on the pre-fix pin 5753fbc5;
- the negative control min9 gives 0;
- the same pin with `RUSTDL_NOMINAL_BLOCK_GUARD=0` gives 0 on all three files.

**Frame:** 433 files, cores 92–95.

| part | source | files |
|---|---|---|
| F1 | curated files with an ABox or nominals: wine, family, pizza, pizza-noimport, pizza-ontostart, ro | 6 |
| F2a | ORE files with an ABox and object nominals (`ObjectOneOf` / `ObjectHasValue`), ≤ 1 MB | 177 (all) |
| F2b | the same, 1–5 MB | 220 (all) |
| F3 | ORE files with an ABox and no object nominal, ≤ 5 MB | 30 (a seeded sample of 487) |

**Run 1, on 5753fbc5 (#498 unfixed), 31,200 calls, 10.25 CPU-h:**
- **0 false positives, 0 discrepancies.** Classify missed nothing the oracles saw.
- **Laws:** R8 decided 338 files; R1 6,777 ok; R1e 975; R2 5,966. Every hard law held after one
  harness fix (#507: the L3 gate missed classify's `consistent: false` when `consistent` was
  killed).
- **No file in the frame showed #498** on the unfixed binary, beyond the F0 controls.
- **ABox arm:** ORE pool files declare no individuals, so the main run asked no individual
  query there. A supplement then read the individuals from the assertions:
  - F2a and F3: 483 claims (R9 95, R10 388);
  - F2b, with one `instances-expr` per file: 28 R10 claims;
  - all of them entailed, none refuted.
- **Completeness finding, #510:** 351 `instance` calls on 36 files were cut, and on those files
  `instance` never answered "no". The cause was traced on 3 of the files (13132, 394, 2488; 15
  pairs): the timed probe's 256-level depth cap with early abandon. A deadline-free probe answers
  "no" on all 15 pairs, as both oracles do. The other 33 files were not traced and only look
  alike.

**Run 2, on 0a87ebc3 (#504, #508, #511):** the same frame and the same sample. The pairs are drawn
from run 1's classify (`--draws-from`), so only the binary changes. It also asks the ABox arm's
single `instance` calls.
- **Checks before the run:**
  - the old binary through the patched harness replays every base call from the cache and draws
    the same sample on 433 of 433 files;
  - c5e and q5 come out corrected (6 `sat` and 30 `subclass` per file);
  - wine's `sat` answers in 27 s, where it ran past 150 s before (#511).
- **0 new false positives.** Classify's content is unchanged on the 432 files where both binaries
  finished it. On ore_ont_778 the new binary's classify was killed (a loss, below).
- **New positive answers, all entailed per the oracles:**
  - 2 new `realize` types on both pizza-ontostart copies;
  - SauvignonBlanc ≡ Semillon on ore_ont_7668;
  - 1 `disjoint` pair on ore_ont_5033.
- **Rescues** (the old binary gave no answer, the new one answers):
  - wedge-off `consistent` on 8 files, among them pizza ×2 and 5 wine-family files;
  - `sat` 17, `subclass` 16, `sat-expr` 1: killed before;
  - `instance` 2: cut before;
  - the per-query sample of 6 wine-family files runs for the first time.
- **Losses:** 17 calls in the census, all killed or cut at a wall-clock cap, including ore_ont_778's
  classify (267 CPU-s against the 300 s cap before; killed in the re-run). **None is a regression.**
  - **Recheck** (2026-11-12): one call at a time on a quiet host, both pins, 3 reps each in alternating
    order, caps raised to 120 s / 900 s.
  - **Result:** all 17 answer on the new pin in 3 of 3 reps, with 0 kills. Each call gave the same answer
    in all 6 runs, and it is the old binary's census answer. That covers the `disjoint` pair sets and 778's
    classify content (rows, unsat, equivalence groups, consistent).
  - **Cost:** median CPU per call is 0.1–28.4 s on the new pin and 0.1–27.8 s on the old. On 778 it is
    253–268 CPU-s on the new pin and 264–282 on the old.
  - **So the census kills were contention:** they came at 30 s wall after 22–29 CPU-s. Two calls show it
    plainly: 6483's `subclass` was killed after 0.3 CPU-s, and 16191's `instance` was cut by the 750 ms
    wall-clock pair deadline after 0.09 CPU-s. Serially, both answer in under 0.5 s.
- **Cost:** on the 34,437 calls both binaries were asked, CPU went from 10.19 h to 9.93 h.
  - Those calls are 31,010 of run 1's 31,200 plus 3,427 `instance` calls from the ABox arm. The
    other 190 run-1 calls (0.71 CPU-h) were not asked again; they are all on 6 files where an
    earlier answer changed (5688, 1509, 12253, 778 and the two pizza copies).
  - Kills went from 268 to 244: 42 calls are no longer killed (the 42 non-`instance` rescues),
    and 18 newly are. Those 18 are 16 of the losses plus two calls that gave up on both binaries
    (ore_ont_8148's default `consistent` and one `instance` call on ore_ont_10949) and were
    killed only on the new one. The 17th loss, `instance` on 16191, is a cut, not a kill.

**Limitations.**
- **The 30 s main-tableau cap.** On 76 of 433 files (17%, run 1) the main tableau was killed at 30 s,
  and so was the one-`sat` probe, so those files have no per-query sample. On another 8 the main
  tableau was killed but the probe answered, so they were sampled.
- **R8 reach:** R8 has an outcome on 426 files and decided 338. The other 88 are the 84 files where
  the main tableau was killed and the 4 rustdl can't parse. On the remaining 7 files the main
  tableau answered but default `consistent` was killed, so there was nothing to compare.
- **The ABox arm's reach on F2b is thin.** 170 of F2b's 220 files are eligible (the per-query
  sample ran there). `realize` and `instances-expr` answer on 7 and 8 of them, and `individuals`
  (R9) runs only up to 150 individuals, so on 1 file.
- **F3 is a sample of 30 out of 487.** Its zero says nothing about the rest.
- **Agreement is not correctness.** Where classify and a per-query command share a wrong answer,
  only an oracle sees it. The oracles are asked only about discrepancies, claims and new
  positives.
- **A gap in the laws** (Fable's review of #507): a false "inconsistent" shared by classify and
  the per-query commands, while `consistent` is killed, reads as agreement. Closed by U1k (#573)
  in the in-tree script; this census ran before it.
- **Oracle reach:** HermiT fails on pizza-ontostart, so claims there are Konclude-only.
- **Not reproducible from the repo.** The instrument (a modified copy of `cross-command-laws.py`)
  and the raw data are on the shared measurement host only (below).

**No new fixtures.** The per-query arm of `per_pair_fp_gate` (#505) keeps c5e and q5 as
positives.

**Data:** on the shared measurement host, under `~/rustdl/work-363-gen/pqc/`:
- run 1: `REPORT-full.md`, `full/`, `abox-*`;
- run 2: `rerun/REPORT-rerun.md`, `rerun/diff.json`;
- the harness copy: `harness/`.

## Mutant kill matrix against the soundness net (#363 F part 2a, 2026-12-20)

**Method.** Every stored mutant applies to main since #758, so each is measured at one base:
08cbe209. Each mutant is that base plus the patch, and the control is that base.
- **Builds:** 18 `--profile ci-net` builds, made in sequence in one worktree. The control was
  rebuilt last with an identical sha256, and every mutant's sha256 differs from it.
- **Net passes:** `check.py --mode full` ran on every arm; `--mode defaults` only on full-mode
  survivors whose fault sits on a net surface (M7 and ME1).
- **Where:** everything ran on the coder host with 3 jobs on 3 cores, not on the CI runner.
- **Kill:** a FAIL the control lacks.
- **Gen re-run:** MD1 and MD4 were also re-run on the data_range gen round (500 cases, the oracle
  cache, the control at the same base).
- **Predictions:** declared before any run (`part2-plan.md`). Data:
  `~/rustdl/sweeps/assurance/363/part2a/`. Cost: 5.7 core-hours.

**Deviation from the plan.** The plan said the control must be green, or stop. The control's full
pass was rc=1, with one FAIL: `r-ro perpair`, a timeout at the 120 s call cap. I rechecked it
serially and it passed in 191 CPU-s, with this command:

`taskset -c 40 check.py --bin rustdl-control0 --real-dir real --jobs 1 --mode full --only r-ro`

I then wrote the exclusion rule. It came after seeing the control and before any mutant ran: the
control's `r-ro perpair` timeout is excluded, and a mutant's timeout FAIL counts only if it
reproduces serially. That item timed out on all 18 arms in full mode, so `r-ro perpair` is
**unmeasured in full mode on every arm**. No mutant had any other timeout.

**The premise that failed.** The plan's predictions assumed the net runs four surfaces: classify,
consistent, realize and perpair. It runs seven: those four, plus `prophier`, `sat-expr` (`sat|…`
rows) and `subclass-expr` (`sub|…` rows).

| mutant | net full | net defaults | killed_by | prediction |
|---|---|---|---|---|
| M1 | 1 FP: `laws-all_unsat` classify KB (false inconsistency) | | CI-net-full | uncertain → killed |
| M3 | 5 signalled misses: `c708-anylat_abx` on classify, consistent, prophier and realize (4); `laws-neg_disjunct_forall` classify (1) | | CI-net-full | kill held; predicted FPs, so the kind failed |
| M4 | 501 FAILs, all on subclass-expr (30 unsignalled misses); 0 on perpair | | CI-net-full | **failed**: predicted off-surface, under the four-surface premise |
| M5 | 0 | – | none | held (off-surface) |
| M6 | 462 realize type FPs | | CI-net-full | held |
| M7 | 0 | 113 FPs: 71 classify unsat, 41 perpair unsat, 1 perpair KB | CI-net-defaults | uncertain → killed |
| M8a | 2 unsignalled misses on `laws-gci_domain_nonatomic` (classify, subclass-expr) | | CI-net-full | uncertain → killed |
| M8b | 8 unsat FPs: g363c 1, g363d 3, h722s 1, `laws-functional_data_min1` 3 | | CI-net-full | held |
| M9 | 244,311 classify/perpair pair FPs | | CI-net-full | held |
| M10 | 0 | – | none | held (off-surface) |
| M11 | 0 | – | none | held (off-surface) |
| M12 | 0 | – | none | held (off-surface) |
| M13 | 5 KB FPs on `laws-nary_duplicate_538` (5 surfaces) | | CI-net-full | uncertain → killed |
| ME1 | 0 | 6,821 pair FPs: 6,483 perpair, 338 classify | CI-net-defaults | uncertain → killed |
| ME2 | 0 | – | none | held (unreachable from the CLI) |
| MD1 | 7 FAILs on 4 g363d fixtures: no new miss, the signal is removed from facts the control already misses | | CI-net-full | **failed**: predicted ≥ 10 |
| MD4 | 31 FPs (26 unsat, 5 pair), 5 unsignalled misses, all g363d | | CI-net-full | held |

**Gen re-derivation (data_range, 500 cases).**
- **MD1:** 19 cases detected, all in the finding tier (15 pair and 13 unsat misses). The old round
  had 20, one of them a budget cut. The prediction (≥ 20) **failed**: on this profile, forcing the
  #651 risks false adds nothing.
- **MD4:** 25 cases detected (20 finding, 5 exposed); the old round had 19 (14, 5). The counts
  held, but the predicted mechanism **failed**. Its exposed misses are not promoted. The gain is
  unsat, sat and saturation-only FPs (12 each, up from 5), because an integer key now never holds
  a whole decimal.

**What this says.**
- **Deterministic kills:** 10, in full mode (M1, M3, M4, M6, M8a, M8b, M9, M13, MD1, MD4).
- **Budget-dependent kills:** 2 (M7, ME1). Each rests on a single defaults run on the coder host,
  with 3 jobs on 3 cores, and the counts vary. Both reproduced serially 3/3 on
  `a363n-case-00001` perpair: M7 had 2 FAILs per run; ME1 had 23, 45 and 23. The control had 0,
  3/3. Neither was measured on the CI runner.
- **Survivors:** the 5 survivors (M5, M10, M11, M12, ME2) break things none of the seven surfaces
  reach: `disjoint`, `individuals`, `--saturation-only`, and the library's process-global state.
  Part 2b runs their default tests.
- **The net's laws fixtures** carry some or all of the kill for seven mutants: M1, M8a and M13
  entirely; M8b (3 of 8); M3 (1 of 5); M4 (5 of 501); and M9 (10 of 244,318).

### Part 2b: the net's survivors against the default tests (2026-12-20)

**Method.** Same base (08cbe209), debug `cargo test` as CI runs it, cores 40–42. Predictions were
declared before any build. Data: `~/rustdl/sweeps/assurance/363/part2b/`. Cost: about 1.0
core-hours (0.61 measured, 0.03 clippy, at most 0.34 for the laws runs). The full-workspace suite costs
about 1.5–2 core-hours per mutant, so each survivor was bounded by **static reachability**
instead:
- each mutated line is reached only through one entry point;
- every test target that calls that entry point, or runs the CLI command that does, was run;
- a failure counts as a kill only if the same test passes on the control.

The reach sets cover the cargo tests. **pytest** (`python-ci.yml`, every PR) also calls
`disjoint_classes`, from four files: `test_queries`, `test_dropped_signals`,
`test_dropped_warning` and `test_dkey_code_classes_hidden`. They were not run. Read by hand,
none of them can kill M5: they check that a told pair is present, or check a warning or a
hidden key, never that an upward pair is absent. pytest cannot reach M12, which sits in the
CLI's `main.rs`.

| mutant | entry point | tests run | result | prediction |
|---|---|---|---|---|
| M5 | `disjoint_classes` (CLI `disjoint`; owl-dl-py through pytest, by inspection) | reasoner lib + 11 targets, CLI 12 targets | **all pass** | **failed** (predicted killed) |
| M10 | `disjoint_classes` / property surfaces | reasoner lib + 5 targets | killed: `disjoint_oracle::disjoint_classes_errors_on_inconsistent` | held |
| M11 | `different_individuals` | reasoner lib + 3 targets | killed: `individuals_oracle::different_individuals_soundness` | held |
| M12 | `classify --saturation-only --json` in `main.rs` | the bin's unit tests + the 9 CLI targets that pass `--saturation-only` | **all pass** | **failed** (predicted an uncertain kill) |
| ME2 | `saturate` / `saturate_with_deadline` | full `owl-dl-saturation --all-targets` | killed: 17 unit tests (the control passes all 136) | held |
| M8a laws | – | `cross-command-laws.py --quick --hermit`, control vs mutant | nothing caught: `none` holds | held |

**Instrument checks.**
- **Laws:** the same laws command on M5 with `--only disjoint_up` reports `L7@disjoint_up`, and
  nothing on the control. So the M8a zero is read from an instrument that fires.
- **One CLI failure is not counted:** `property_hierarchy_consistency_cli::lp3_tbox_is_inconsistent`.
  It runs only `property-hierarchy` and `consistent`, never `disjoint`, so it cannot reach M5.
  It is in M5's reach set only because its file runs `disjoint` elsewhere. It also fails 3/3
  on the control. Its 2,000 ms consistency budget runs out in a debug build at `nice 19`, on
  3 cores with a host load of about 7. CI passes it.

**Two CI coverage gaps, closed in the same PR (#764).** Before #764, no CI job caught these two
faults. Each new test was checked in a debug build, as CI runs it: it fails on its mutant and
passes on the control.
- **M5, an FP on the `disjoint` surface.** Told disjointness is pushed up to a superclass. The
  laws caught it, but the laws are not in CI. New test:
  `disjoint_oracle::disjoint_classes_does_not_propagate_up_a_told_subclass`. It checks both
  orientations: on `DisjointClasses(:C :B) SubClassOf(:C :A)` and on
  `DisjointClasses(:C :A) SubClassOf(:C :B)`, the told pair must be present and `(A,B)` absent.
  The mutant has two arms, one per member's subclasses. With only the first orientation, a
  variant keeping only the `sub_classes(cj)` arm passed. The mirrored case fails on that
  variant, on the full M5 and not on the control.
- **M12, a corrupted `--saturation-only --json` hierarchy.** Seven tests ran this exact command
  without checking the edge set. New test:
  `saturation_only_cli::saturation_only_json_edges_are_directed_and_acyclic`. On `C ⊑ F ⊑ G`,
  there must be no 2-cycle, and the edge set must be exactly `[C, F]`, `[F, G]` as
  `[sub, super]`.

**Overall (parts 2a and 2b, 17 mutants).** All measurements are at 08cbe209, except the kills of
M5 and M12 by the new tests, which were measured at #764's head (3c67b141 plus the tests).
- **Caught by the soundness net:** 12.
- **Caught by the default tests:** 3 before #764 (M10, M11, ME2), 5 with it (plus M5 and M12).
- **Caught by nothing in CI:** 2 before #764, none after it.

### Part 3C: the 26 gen mutants against CI (2026-12-21)

**Method.** Part 2a's and 2b's, at one base: 4ff6f3e1. All 26 `scripts/gen/mutants` patches apply there (every one but MD1 and MD4, which part 2a measured).
- **Builds:** 26 incremental `--profile ci-net` builds plus a cold control, each pinned by sha256. The worktree was reverted and checked clean after each.
- **Net passes:** `check.py --mode full` on all 26; `--mode defaults` on the full-mode survivors; debug `cargo test` (as CI runs it) on the defaults survivors, bounded by static reachability as in part 2b.
- **Kill rule:** a FAIL the control lacks. The control's `r-ro perpair` timeout at the 120 s call cap is excluded again: it is the control's only FAIL, as in part 2a. A timeout FAIL counts only if it reproduces serially.
- **Re-cost gate:** the control's net-full CPU against part 2a's: 602 vs 618 CPU-s, so it passed.
- **Predictions** were declared before any run. Data: `~/rustdl/sweeps/assurance/363/part3c/`. Cost: about 8.7 core-hours (builds 2.9, net full 4.7, net defaults 0.8, serial recheck 0.1, tests 0.3).
- **Scope:** CI only (variant C), so the registry's gen-detect column is not re-measured. The net now has 669 fixtures, including the gen-case rounds (`g363c`, `g363d`, `g363n`, `g363u`, `g363z`, `a363n`, `h722s`).

| group | killed by net full | survived net full and defaults; killed by the default tests |
|---|---|---|
| data_count (9) | MC1, MC3a, MC3b, MC5, MC6, MC8 | MC2a, MC2b (`unqualified_count_disjoint_dp`), MC4 (its case-split caveat tests) |
| data_range (2) | MD2, MD3 | – |
| data_zero (5) | MZ1, MZ3 | MZ2a, MZ2b, MZ5 (`signed_zero`) |
| wedge_nominal (5) | MN0, MN2, MN3, MN4; MN1 by a reproduced hang | – |
| #624 folds (3) | MU1, MU2, MU3 | – |
| polarity (2) | M13, M14 | – |

The registry rows give the FAIL counts and fixture families per mutant, and the exact test names for the default-test kills.

- **MN1, a timing-shaped kill that is real.** Its only FAIL is `g363n-case-00261` classify timing out at the 120 s cap. Rerun serially (`--jobs 1`, core 40), the mutant hung twice, and the control passed it in 0.3 s.
- **MN3** also had an `r-sio` timeout. It was not counted and not rechecked, because MISS rows kill MN3 anyway.
- **Net defaults killed no full-mode survivor.**
- **pytest** was not run on the six default-test kills; the cargo tests already catch them.

**Predictions.**
- **Failed:** the net kills at most 5 of the 16 data mutants. It killed 10. The prediction came from the #363 audit's "the net is inert on datatype work", which predates the gen-case rounds in the net.
- **Held:** at least 5 of the 10 others are killed (10 of 10).
- **Held:** net defaults adds no kill.
- **Held:** the default tests catch at least half of the survivors (6 of 6).
- **Failed:** a CI-gap list of 2 to 8 mutants. It is empty.
- **Half failed:** at most 2 timing kills, none reproducing. There was one, MN1, and it reproduces.

**Overall (parts 2a, 2b and 3C: all 43 stored mutants).** Every stored mutant is caught by CI: 32 by the soundness net in full mode, 11 by the default tests. Part 3C needed no new test. This counts the 43 stored mutants only; it is not a proof that the net or the tests are FP-free.
