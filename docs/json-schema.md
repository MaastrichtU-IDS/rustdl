# rustdl `--json` output schema (v1)

Consumed by the Protégé plugin. Every object carries `"schema_version": 1`.
All arrays are sorted (byte order); pairs are `[sub, sup]`.

## `no_verdict` / `no_verdict_pairs` (#462)

Added without a `schema_version` bump to `classify` (`no_verdict_pairs`, an int) and to
`consistent`, `disjoint`, `individuals`, `property-values`, `justify`, `prove`, `sat-expr` and
`subclass-expr` (`no_verdict`, a bool); since #493 also to `realize` and `instances-expr`
(`no_verdict`, a bool), whose instance probes use `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` (default
750; `0` = no deadline).

**Meaning: a probe ended in `NoVerdict` on an internal limit**, likely a reasoner bug (#449):
- a probe with NO deadline. It searches to a far larger decision depth, so a `NoVerdict` there
  is an internal limit (a saturation stall, as in #437);
- since #475, any probe whose deterministic saturation **stalled** (ran out of iterations),
  budgeted or not.
 The command also prints a "likely a reasoner bug" note on stderr and
**exits 3**. The probe takes its sound default ("satisfiable", "not subsumed", "not entailed",
"consistent"), and `incomplete` (or `status: "unknown"`) is set too.

It does **not** mean "any `NoVerdict`". On a probe with a deadline that did not stall (a pair budget, such as
`classify`'s default `--pair-timeout-ms` or the 1000 ms default of `disjoint`, `individuals` and
`property-values`), a `NoVerdict` is the routine decision-depth cut (#288): it sets only
`incomplete` (and, in `classify`, `depth_capped_pairs` and the depth-limit banner line; in
`realize`, `instances-expr` and `justify`, `depth_capped`), not this field, and the exit code
follows the command's usual give-up convention. So these fields are `false` / `0` on a
budgeted run whatever the tableau did, and `--pair-timeout-ms 0` is the setting under which they
can fire.

**After a positive answer (#493).** The query commands that run the #369 lazy consistency
check (`sat-expr`, `subclass-expr`, `instances-expr`, `individuals`, `property-values`; in text
mode also these, and `instance`, `instances`, `sat`, `subclass` and `explain`) set `no_verdict` when that
check's own probe stalls: the #344 data-counting verify, or the bounded main-tableau tail. Then:
- the answer stands, and `consistency_undetermined` is set with `no_verdict`;
- `incomplete` is NOT set, because the answer itself was decided;
- the command prints #449's note and exits 3.

A decision-depth cut in that check is plain `consistency_undetermined`.

## `saturation_inverse_cuts`

The outputs of `classify` (also with `--saturation-only`) and `consistent` have this field, because the
saturation reasons with inverse roles there by default. `RUSTDL_SAT_INVERSE=1` turns that on for every
command, and then every output below except that of `verify-el --json` has the field; with
`RUSTDL_SAT_INVERSE=0` none has it (unless `RUSTDL_SAT_UNION=1` is set):

```
"saturation_inverse_cuts": { "bound": u64, "deadline": u64 }
```

It counts the saturations of the run in which the reasoning with inverse roles stopped early: at
one of its bounds (on contexts, which grows with the ontology unless `RUSTDL_SAT_INVERSE_MAX` sets it,
what they store, the size or nesting of the
classes made from role chains) or at a deadline. All that was derived is entailed. An entailment
that needs an inverse role may be missing, unless another engine found it. `bound` is not part of
`incomplete`, because more time changes nothing. A deadline cut of the saturation that `classify`
answers from sets `incomplete`. The same counts are written to stderr as a note, and Python has
them as `saturation_inverse_cuts()`. Added without a `schema_version` bump.

## `saturation_union_cuts`

With `RUSTDL_SAT_UNION=1`, and only then, the same outputs have this field:

```
"saturation_union_cuts": { "bound": u64, "deadline": u64, "classes_only": u64 }
```

It counts the saturations of the run that did less with unions than the flag allows: stopped at a
bound (the ones above, or the size of what is written for unions), stopped at a deadline, or split
unions only for the classes and not for their successors, because there are too many contexts
(`RUSTDL_SAT_UNION_EVERYWHERE`, 100,000). All that was derived is entailed. An entailment that needs
a member of a union ruled out may be missing, unless another engine found it. A saturation that
was cut before it split anything counts at a deadline here and in `saturation_inverse_cuts`. `bound` and `classes_only`
are not part of `incomplete`; a deadline is, as above. Zeros do not mean that all unions are decided: the
rules have limits of their own. The same counts are written to stderr as a note, and Python has
them as `saturation_union_cuts()`. Added without a `schema_version` bump.

## `saturation_count_cuts`

The outputs with `saturation_inverse_cuts` have this field, with or without the flags above, but
only if it is above zero:

```
"saturation_count_cuts": u64
```

It counts the saturations of the run that stopped at a bound while they counted the successors of
a class that are provably distinct: 2,000 comparisons for one count beyond the first try, or
500 million steps in all. All that was derived is entailed. What follows from a `≥n`, or from a `≤n`
that is broken, may be missing, unless another engine found it. It is not part of `incomplete`. The
same is written to stderr as a note, and Python has it as `saturation_count_cuts()`. Added without
a `schema_version` bump.

## `unread_existentials`

`classify --json` has this field, except with `RUSTDL_UNREAD_ROLES=0`, `--n2-classify` or
`--saturation-only`, and when the parse ran out of time:

```
"unread_existentials": { "left_out": int, "put_back": int, "full_run": bool,
  "full_run_reason": string|null, "not_used": string|null, "scan_ms": int }
```

Unless `RUSTDL_UNREAD_ROLES=0` turns it off, `classify` leaves out the axioms `A ⊑ ∃r.F` whose properties no
axiom reads: none of them can change the answer unless a class in `F` is empty. `left_out` is
their number, annotations ignored. If a class in some `F` is proved empty and its `A` is not, such axioms
are put back (`put_back`, not in `left_out`) and the classification starts again, up to three times. If
that does not help, or if a class was not shown to have a member, the whole ontology is classified
after all (`full_run`); the result and every other field are then those of that run, and `left_out` and `put_back`
say what was tried. `full_run_reason` is a text for people: a class is empty (and why no more axioms were put
back), a class was not shown to have a member, no checked model was made (and why), the consistency of the rest is
undetermined (and no checked model decides it), a limit cut the run, or an error. `not_used` says why nothing was left out: fewer than 300
such axioms (`RUSTDL_UNREAD_ROLES_MIN`) or less than one axiom in 50, a `--global-timeout-ms`, something in the ontology for which this is
not proved to be safe, such as an individual in a class axiom, or a rest outside the EL fragment
where the run could not show that the classes have members: with `RUSTDL_SHARED_MODEL=0`, or with an axiom that the
checker of the models does not support, such as a data property domain.

With a rest outside the EL fragment, a result with axioms left out rests on a
checked model of the rest, so `relies_on_trusted_consistency` and `consistency_undetermined` are then `false` and
`consistency_wedge_clauses_refused` and `_deferred` are 0. Inside it, the main tableau tries for up to 2 s
(`RUSTDL_WEDGE_BLOCK_VERIFY_MS`) to prove the consistency if a left-out axiom could be what makes the run on the whole
ontology do so.

All other fields are about the ontology that was classified, except those about
the input (`dropped`, `collapsed_operands`, `universal_role_ordinary`, `data_case_split_risk`,
`nonsimple_out_of_profile`), which are the same for both. Added without a `schema_version` bump.

## `classify --json`

```json
{ "schema_version": 1, "consistent": bool, "incomplete": bool,
  "prep_timed_out": bool, "conversion_timed_out": bool, "parse_timed_out": bool,
  "completeness_guaranteed": bool, "trusted_sat_refutations": int,
  "wedge_hierarchy_blind": bool, "wedge_abox_blind": bool,
  "wedge_abox_demoted": int, "tbox_individuals_unseeded": bool,
  "consistency_undetermined": bool,
  "matrix_closure_added_pairs": int, "no_verdict_pairs": int,
  "depth_capped_pairs": int,
  "wedge_clauses_deferred": int, "complex_disjoint_unverified": int,
  "consistency_wedge_clauses_refused": int, "consistency_wedge_clauses_deferred": int,
  "unsatisfiable": [iri], "equivalent_groups": [[iri, ...]],
  "direct_subsumptions": [[sub_iri, sup_iri], ...],
  "dropped": { "<axiom kind>": int },
  "collapsed_operands": { "axioms": int, "vacuous": int },
  "universal_role_ordinary": bool, "data_case_split_risk": bool,
  "wedge_block_validation": { "sat_exits": int, "validated": int, "invalid": int,
    "unvalidatable": int, "truncated": int, "not_star_exits": int, "back_readable_exits": int,
    "distrusted": { "classes": int, "pairs": int, "undecided": int }, "repaired": int },
  "shared_model": { "certified": int, "open_pairs": int, "refuted_pairs": int,
    "proved_empty": int, "clash_candidates": int, "not_used": string|null, "cut": string|null,
    "wall_ms": int } }
```

`wedge_block_validation` (#661, #896) = the check of the hypertableau's models, on by default since
0.9.0 (absent with `RUSTDL_WEDGE_DISTRUST_INVALID=0`; added without a `schema_version` bump). Of
`sat_exits` models, `validated` passed and `invalid` failed. A failed one is not used: either a
second search gave an answer (`repaired`), or the main tableau was asked about its class or pair
(`distrusted`; `undecided` of them got no answer, and then `incomplete` is set). `unvalidatable`
models could not be judged (`truncated` of them for lack of steps) and are still trusted, so an
answer may be missing; that alone does not set `incomplete`. `not_star_exits` and
`back_readable_exits` describe the clauses, for diagnosis. All are 0 where the hypertableau was not
needed. Some settings add fields: `completed` and `deep_unjudged` (`RUSTDL_WEDGE_DEEP_BODIES=1`:
of `validated`, the models that passed after classes were added to them, and of `unvalidatable`, those
beside an axiom whose left side reads two or more steps), `uncovered` (`RUSTDL_WEDGE_DISTRUST_GAPS`), `rechecked`, `changed`
and `undecided` (`RUSTDL_WEDGE_RECHECK_FLAGGED=1`), and `flagged_sat_classes`, the classes called
satisfiable from a model that was not validated, which can be a long list (either of those,
`RUSTDL_WEDGE_BLOCK_VALIDATE=1` or `RUSTDL_WEDGE_DISTRUST_INVALID=2`). `consistent --json` has the
same field without `distrusted`; its counts are those of the consistency check.

`shared_model` = what one finite model, checked against the axioms of the input, contributed. Absent
with `RUSTDL_SHARED_MODEL=0` and with `--saturation-only`; added without a `schema_version` bump.
`certified` classes have an element in the model, so they are satisfiable and needed no search of
their own; `refuted_pairs` counts the decisions "not subsumed" taken from it, which are proved and
not in `trusted_sat_refutations`; `open_pairs` had to be tested. `proved_empty` classes were
proved unsatisfiable from few axioms; `clash_candidates` were only searched first. `not_used` says why
there was no model, for example an axiom that the checker does not support (data axioms,
`SameIndividual`) or a bound; the usual search then answers, so that alone does not set
`incomplete`. Building stops after two minutes, or 6 ms for each class that needs a search if that is
longer; `RUSTDL_SHARED_MODEL_MAX_MS` sets another limit (`0`: none). `cut` names
the limit (time, contexts, memory…) that stopped it when some classes were certified already; the others
are searched. Contexts are limited to 100 for each class and individual, at least 20,000 and at most a million. The proofs
for clash candidates come after it and may take as long again, or 10 s. `wall_ms` is the time of all this. The field never raises `completeness_guaranteed`.

`incomplete` = some class pair or per-class unsat probe was cut without a verdict and took its
sound default (not subsumed; satisfiable), or a preparation cut left a partial closure; the hierarchy is sound (no false subsumptions) but may miss real ones. A cut is
any of: a deadline (per-pair, preparation, conversion or the global one), the node cap, the
tableau's decision-depth limit (counted in `depth_capped_pairs`), a #462 `NoVerdict` (counted
in `no_verdict_pairs`), or a bound-the-tail skip (`RUSTDL_BOUND_DIVERGED_TAIL`,
`RUSTDL_BOUND_STALL_TAIL`). Before #574 this said "hit the time budget" only, which the code
has not matched since the node cap and depth-limit cuts were recorded (#218, #288, #462). With
`RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE=0` a cut per-class unsat probe is not counted.

`prep_timed_out` = the `--global-timeout-ms` budget ran out during preparation
(EL saturation or building the prepared ontology; parsing and conversion are
cut only with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, see `parse_timed_out` and
`conversion_timed_out`), so only a partial saturation closure is reported and
consistency was not fully checked (`consistency_undetermined` is normally set too). Implies
`incomplete`. It can fire at the default settings, whenever the budget is still
meetable when prep bounding is decided. By default a budget already spent at
that point leaves preparation unbounded, and an empty partial closure is re-run
unbounded; `RUSTDL_HARD_GLOBAL_DEADLINE=1` removes both fallbacks, so there the
closure may be empty (#162).

`conversion_timed_out` = with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the budget ran
out while the ontology was being converted, so only part of it was read (#162).
Axioms past the cut were neither reasoned over nor counted in `dropped`, and
classes they declare may be missing from the output. Implies `prep_timed_out`,
and so `incomplete`. Never set in the default mode, where conversion always
finishes.

`collapsed_operands` (#538) = n-ary axioms (`DisjointClasses`, `DifferentIndividuals`,
`DisjointUnion`, `Disjoint`/`EquivalentObjectProperties`, …) that repeated an operand.
Their operands are a set (OWL 2 Structural Specification §2.1), so a repeat says
nothing: `DisjointClasses(:C :C)` does not make `C` unsat. `vacuous` counts those left
with one operand, which say nothing at all (a one-member `DisjointUnion`, still `D ≡ C`,
and a one-property `HasKey` are not counted). Not an under-approximation under the set
reading, so it is separate from `dropped` and never affects `completeness_guaranteed`;
Konclude and `HermiT` keep the repeats, which is how a list reading would differ. The count
is taken over every component before conversion, so under a conversion cut it includes
axioms past the cut; `parse_timed_out` reports 0. `consistent --json` carries the same
field.

`parse_timed_out` = with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the budget ran out
while the file was still being parsed, so nothing was classified: every list is
empty, `consistent` is `true` only in the sense "not checked", and every other
cut flag (`conversion_timed_out`, `prep_timed_out`, `incomplete`,
`consistency_undetermined`) is set (#162). The parser cannot be interrupted;
the CLI stops waiting for it and exits. `RUSTDL_PARSE_DEADLINE=0` waits for the
parse instead. Never set in the default mode. The Python `Classification` has
no such flag: the Python API parses before any budget applies.

`completeness_guaranteed` = **the flag to read if you want to know whether the
hierarchy can be trusted as complete** (#124). `true` only on a fragment where
the engine that answered is provably complete (pure EL), and only when no pair
was cut (`incomplete` is false), `wedge_hierarchy_blind`, `wedge_abox_blind`,
`tbox_individuals_unseeded` and `consistency_undetermined` are false,
`wedge_clauses_refused` and `derived_same_undecided` are 0, and `dropped` is
empty. `docs/assurance/completeness-guarantee-ledger.md` lists each condition
with its source issue and test.

`wedge_hierarchy_blind` = the wedge decided pairs without its role-hierarchy
matching (Layer A off: `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0`, or the role closure
exceeded `RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE`) on an ontology with a
non-trivial role hierarchy (#214). Entailments needing sub-role, inverse or
symmetric reasoning may then be missing. A separate field, because nothing was
cut: it does not set `incomplete`.

`wedge_abox_blind` = classify trusted a wedge model that touches a nominal while
some `ABox` fact did not apply in it (#533). That wedge sees the facts of the
individuals in the nominal reach only, and object-property assertions only under
`RUSTDL_CLASSIFY_NOMINAL_OPA=1`; a fact it does see applies only on a node that
carries the individual, so a model lacking that individual counts too. A model that touches no
nominal is not counted: it can be united disjointly with any model of the full
KB. A subsumption or an unsatisfiable class that depends on an individual's facts
may be missing. A separate field: nothing was cut, so it does not set
`incomplete`. With `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` (default off) those
models are demoted to the main tableau instead, counted in `wedge_abox_demoted`
(0 with the flag off), and this field stays false. Expect it on almost any input
with both a nominal and an `ABox`: it is set on 353 of the 374 consistent ORE
ontologies of that kind that finish at 60 s (every one of which already had
`completeness_guaranteed: false`).

`tbox_individuals_unseeded` = some classify probe did not instantiate an individual
named in a `TBox` nominal (`{b}`, `ObjectHasValue(S b)`) that has no `ABox` fact: no
`ABox` axiom at all, or (for the wedge) only `DifferentIndividuals`, because
`RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` is off, the default (#608). Every named individual
exists in every model, so what the `TBox` says about it (`{b} ⊑ ∃S.{a}`) can force a
subsumption or an unsatisfiable class that classify then misses while `subclass`
finds it. A separate field: nothing was cut, so it does not set `incomplete`. The
flag seeds those individuals and clears it, unless `RUSTDL_CLASSIFY_WEDGE_NOMINALS=0`.
Set on 56 of the 406 ORE ontologies with a nominal that classify finishes at 60 s.

`consistency_undetermined` = the KB-level inconsistency pre-check reached no
verdict: a route gave up, or was skipped because `--global-timeout-ms` had
already run out (#162), or classify's consistency probe was admitted (an
unsatisfiable class, an incomplete `ABox` run, or counted data values) and gave
up (#446). Under `--saturation-only` it is set whenever the input is not pure
EL (#539): only the saturation closure looked for a clash. A consistency wedge that
the pre-check's time limit cut, after an `ABox` saturation that was not cut, runs again
after the classification, for up to half of the time taken until then and at most 12 s
(`RUSTDL_CLASSIFY_INCONSISTENCY_RETRY`, in percent), if that is longer than the first
time; the field is set if that gave no verdict either. That limit is soft: preparing the
second time does not look at the clock, and the check of data values that follows a model
has its own limit. `consistent: true`
then means "no clash found", not "proven consistent". A separate field; it does
not set `incomplete`.

`universal_role_ordinary` (#543, no `schema_version` bump) = the ontology uses
`owl:topObjectProperty` (or a property above it, or `owl:topDataProperty` outside the
super-property position) where its universal-role semantics could change an answer, and
rustdl reads it as an ordinary property. Positive answers are sound; a negative answer or
a missing entailment may be wrong. It voids `completeness_guaranteed`, is `false` when the
ontology is proved inconsistent, and comes with one stderr note. The same field, with the
same meaning, is on `consistent`, `realize`, `disjoint`, `individuals`, `property-values`
(where a property above top also sets it: it relates every pair, which the output does not
list), `property-hierarchy`, `sat-expr`, `subclass-expr`, `instances-expr`, `justify`,
`prove` and `verify-el`.

`data_case_split_risk` (#589, no `schema_version` bump) = some data range that is not a
single value meets another range of its value space without a seeded `⊑` into it. rustdl
reads data ranges as atomic keys and never reasons by cases over values, so an entailment
that needs the split can be missed: `C ⊑ ∃d.{1,2}`, `hasValue(d,1) ⊑ E` and
`hasValue(d,2) ⊑ E` entail `C ⊑ E`. Positive answers are sound; a negative answer or a
missing entailment may be wrong. The detector is coarse (role- and polarity-blind), so the
flag can be set where nothing is missed. It voids `completeness_guaranteed` (condition 12),
is `false` when the ontology is proved inconsistent, and comes with one stderr note. It sits
beside `universal_role_ordinary` on every command listed above, and on `unlowered`.

**`incomplete: false` does NOT mean complete.** It means no class pair or per-class unsat probe was cut (other give-ups, such
as `consistency_undetermined` or `derived_same_undecided`, have their own fields).
There are Horn ontologies where `classify` misses a subsumption both Konclude and
HermiT derive while `incomplete` is `false` and `consistent` is `true`. Before #568,
`trusted_sat_refutations` read `0` there too (Horn was exempt), so every field read
clean on a wrong answer; it now reads non-zero (4 on `X ⊑ ∃r.B`, `Domain(r, ∃s.Z)`,
`∃s.Z ⊑ W`), which says verdicts rest on a trusted `Sat`, not which one is wrong.
`completeness_guaranteed` is the field that says the answer may be incomplete, and it
is `false` there.

`trusted_sat_refutations` = verdicts taken on the wedge's own trusted `Sat`
without the tableau (#66, #568): pairs refuted per pair, pairs pruned from the
label cache, snapshot-replay refutations, and classes taken as satisfiable from
their wedge label. A count of decisions, not of distinct pairs (a pair can be pruned
in both the walk and the sweep); undecided pairs below a pruned super are not
included. No fragment is exempt
(`PureEl` reads 0 because no wedge runs there). An exposure count, not a defect
count; `0` does not imply completeness either. The label channels are not gated by
`RUSTDL_HYPERTABLEAU_TRUST_SAT`: to verify everything, set it to `0` together with
`RUSTDL_LABEL_HEURISTIC=0`.

`matrix_closure_added_pairs` = pairs the transitive closure of the recorded
relation added (#448, `RUSTDL_CLASSIFY_CLOSE_MATRIX`, default on; `=0` disables): pairs recorded
not-subsumed (a cut, or a trusted wedge `Sat`) that recorded subsumptions
imply. Each is sound, since every recorded pair is. Diagnostic only: it does
not set or clear `incomplete`. `0` when the closure is off (`=0`). With the closure
on, an incomplete run's `direct_subsumptions` and `equivalent_groups` are
those of the closed relation, so they can differ from the closure-off output
while the transitive closure of the answer is the same.

`no_verdict_pairs` (#462, #475) = of the timed-out pairs, probes (per-class unsat probes and
pair probes) that ended in `NoVerdict` with no deadline (e.g. under `--pair-timeout-ms 0`) or
after their saturation stalled; see the
`no_verdict` section above. Each also counts toward `incomplete`, but not as a depth-limit cut.

`wedge_clauses_deferred` (#600, without a `schema_version` bump) = the classify wedge clausifier's
deferral events: encodings of the input's axioms it skipped, so its trusted `Sat` can miss what they
entail (one axiom can count more than once; 0 is not proof the wedge saw the whole KB). On the
full clause set (#600's fix, on by default since #613) the complex `DisjointClasses` /
`DisjointUnion` members are encoded, except trigger-less ones past a cap of 2 per clausification,
which it defers and counts; with `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT=0`, or when the full tier was
cut (the weaker tier's stats are then reported), it counts every such member. Besides those, what we
observed deferred on the ORE pool is the antecedent DNF cap; the reflexive-derived cap can also defer.

`complex_disjoint_unverified` (#613, without a `schema_version` bump) = on an ontology with a #600
fallback site, classify runs the clause set without the fallback first (main's answers, with the
caller's budgets) and then the full one under `RUSTDL_COMPLEX_DISJOINT_VERIFY_MS` (default 30 000;
`0` skips it). Positives from either run stand; a pair or probe the full run did not decide keeps the
weaker run's verdict and is counted here (at least 1 when the full run did not finish). A miss, never
a false positive; separate from `incomplete`, since no pair took a default beyond what the weaker run
reports. 0 when the full run decided everything, the ontology has no fallback site, or the flag is
off. 0 does not mean every complex member was verified: past `TRIGGERLESS_FALLBACK_CAP` (2 trigger-less fallbacks per clausification) the full tier defers the rest too, and `wedge_clauses_deferred` counts them.

`consistency_wedge_clauses_refused` and `consistency_wedge_clauses_deferred` (#558, without a
`schema_version` bump) = when `relies_on_trusted_consistency`, the consistency wedge's refused clauses
and deferral events (as `consistent --json` reports them), 0 otherwise; the refused count also reads 0
with `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED=0`. That is a different wedge from `wedge_clauses_refused`
here, which is classify's own and clausifies no `ABox`.

`depth_capped_pairs` (#288; in the JSON since #574, without a `schema_version` bump) = of the cut
pairs and probes, those cut by the tableau's decision-depth limit, directly or through early
abandon, rather than by a deadline or the node cap. A larger `--pair-timeout-ms` or node cap does
not recover them; the deadline-free search (`--pair-timeout-ms 0`), whose limit is far larger,
may. Each also counts toward `incomplete`. The text banner's depth-limit line reports the same
count.

`equivalent_groups` lists only *satisfiable* equivalence classes; unsatisfiable
classes are reported in `unsatisfiable` (they are all mutually equivalent to
`owl:Nothing`).

## `consistent --json`

```json
{ "schema_version": 1,
  "consistent": bool,
  "incomplete": bool,
  "relies_on_trusted_consistency": bool,
  "wedge_clauses_refused": int,
  "wedge_clauses_deferred": int,
  "complex_disjoint_unverified": int,
  "no_verdict": bool,
  "dropped": { "<axiom kind>": int },
  "collapsed_operands": { "axioms": int, "vacuous": int },
  "universal_role_ordinary": bool, "data_case_split_risk": bool,
  "data_case_split_risk": bool }
```

`incomplete` (#182) means `consistent: true` is a give-up in its sound
direction (the fall-through tableau's deadline or node cap, the #344
data-counting verification giving up, or (#449) the tableau's internal limit,
`NoVerdict`, on a probe with no deadline, reported on stderr as a likely bug), not a
verdict; the exit code is then 3. A `NoVerdict` on the bounded fall-through probe (the
wedge route, `RUSTDL_CONSISTENCY_FALLBACK_MS`) is the decision-depth cut and counts as
that probe's ordinary give-up (#462), unless the probe's saturation stalled: that is the
likely-bug `NoVerdict` too (#475). On the deadline-free `NoVerdict` path `wedge_clauses_refused` is not reported (0),
`relies_on_trusted_consistency` is `false` and `no_verdict` (#462) is `true`.
`wedge_clauses_refused` (#357) counts clauses the consistency wedge cannot
match, so a wedge `consistent` may miss a clash; 0 when the wedge was not
consulted. `wedge_clauses_deferred` (#558, added without a `schema_version` bump)
counts that wedge clausifier's deferral events: encodings of the input's axioms it
skipped, so the wedge never sees them (one axiom can count more than once, e.g. a
`DisjointUnion` with two complex members reads 3). It has the same consequence.
Unlike `wedge_clauses_refused` it is not silenced by
`RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED=0`, which exists for the refused count's
over-report (#357). `complex_disjoint_unverified` (#613, without a `schema_version` bump) is 1
when `consistent: true` rests on the consistency wedge's `Sat` over the clause set without #600's
fallback because the re-decision on the full clause set was cut or skipped
(`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`); a re-decided `consistent` reports the full clause set's
refused and deferred counts. Neither 0 proves the wedge saw the whole KB: some drops are not
counted (the axiom kinds the clausifier ignores; and, unless the opt-in
`RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` is on, the pairwise-disjointness half of a
`DisjointUnion` whose members do not encode, which that flag clausifies or counts). `dropped` counts the axioms
rustdl does not reason with, as in `classify --json`.

`relies_on_trusted_consistency` was added in #392, without a `schema_version`
bump. It is `true` when `consistent: true` rests only on the consistency wedge's
`Sat`, which no main-tableau run verified (the wedge is not proven complete).
It is also `true` after a main-tableau model where `data_case_split_risk` is set and the
ontology has individuals (#918): the main tableau does not split data values by cases either.
It is not a give-up: `incomplete` stays `false` and the exit code stays 0. It is
never `true` with `consistent: false`, which is a witnessed clash. The same name
and meaning as in `sat-expr`, `subclass-expr` and `prove --json` (#401).
`RUSTDL_WEDGE_CONSISTENCY=0` decides on the main tableau instead, with no deadline
(`RUSTDL_CONSISTENCY_FALLBACK_MS` bounds only the wedge route's fall-through), so on a hard
ontology it may not finish (wine does not, #490). Its only give-ups are the node cap
(`incomplete`) and the tableau's internal limit (`no_verdict`: a stalled saturation or the
depth cap), #497.

## `realize --json`

```json
{ "schema_version": 1, "incomplete": bool, "witness_prune_active": bool,
  "witness_prune_may_drop": bool, "witness_prune_reasons": [string],
  "direct_types_unverified": bool, "direct_types_depth_capped": bool,
  "relies_on_trusted_consistency": bool, "complex_disjoint_unverified": int,
  "no_verdict": bool, "depth_capped": bool, "saturation_only": bool,
  "universal_role_ordinary": bool, "data_case_split_risk": bool,
  "individuals": [ { "iri": iri, "types": [iri], "direct_types": [iri] } ],
  "dropped": { kind: count } }
```

Every listed type is entailed. The flags are separate claims; apart from
`witness_prune_may_drop` (which needs `witness_prune_active`), none implies
another:

- `incomplete` = an instance probe was cut (deadline, node cap or depth limit),
  so a type may be MISSING from `types` and `direct_types`.
- `depth_capped` (#574) = at least one cut instance probe hit the tableau's decision-depth
  limit; implies `incomplete`. A larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does not
  help; the deadline-free probe (`=0`) may. It covers the instance probes only: a depth cut in
  realize's own classification step sets neither field. Under `--json` the cut warning is also
  printed on stderr since #574.
- `complex_disjoint_unverified` (#613, without a `schema_version` bump) = 1 when these
  types come from the realization on the clause set without #600's fallback, because the
  realization on the full clause set was cut (`incomplete` there) or skipped
  (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS=0`): a type, or the inconsistency, that only those
  axioms entail can be missing. Realize has no global deadline, so the full run is bounded
  only by the per-probe budgets.
- `witness_prune_active` = the pseudo-model witness prune was applied, so some
  non-memberships were skipped rather than refuted. It is true on almost every
  off-fragment ontology with individuals.
- `witness_prune_may_drop` = the prune was applied AND its witness has a known
  reason to lack an entailed type (#387), so a type may be MISSING without
  `incomplete` being set. `witness_prune_reasons` names the reasons (empty when
  the prune was not applied):
  - `branched`: the witness search chose a disjunct or a `≤n` merge, so its
    labels are one branch's pre-model;
  - `deferred_clauses`: the clausifier set axioms aside from the witness engine;
  - `refused_clauses`: the witness engine's matcher refuses some clauses;
  - `reseed_net_off`: the #137 re-seed net is not running (`RUSTDL_RESEED_VERIFY=0`
    or `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`);
  - `inverse_functional_max_off`: `RUSTDL_INVERSE_FUNC_MAX=0`;
  - `wedge_model_non_equality_block`: the witness is a consistency-wedge graph with a
    non-equality (subset) block, which need not be a model (#661), so the witness may be
    a wrong model.

  `false` with the prune applied means **no known reason for loss**: the witness
  came from the engine's deterministic closure over its full clause set, with no
  choice taken. It is **not a guarantee**: it rests on that closure being
  complete as implemented, and the bake-off behind it found no loss in either
  bucket, so it has no positive control.
- `direct_types_unverified` = some individual has two `direct_types` whose
  subsumption was left undecided (#388), so a `direct_types` entry may be a strict
  superclass of another; `types` is unaffected. Off the saturation fast path such
  pairs are checked with the main tableau, so it is set only when a check was cut
  (or `RUSTDL_REALIZE_VERIFY_DIRECT=0`). The saturation-only realize runs no check,
  so there any undecided pair sets it. It does not cover a type dropped through
  `incomplete` or the prune, which can also leave a superclass listed. It is also not
  implied by `incomplete`: a cut in realize's own classification step leaves the pair
  to this check, so with both cut, `direct_types_unverified` is set and `incomplete` is
  not (#583).
- `direct_types_depth_capped` (#583, no `schema_version` bump) = with
  `direct_types_unverified`, at least one check was cut by the tableau's decision-depth
  limit: a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` does not help, `=0` (no deadline) may.
  `false` with `direct_types_unverified` set: a deadline or the node cap cut the checks
  (a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or `RUSTDL_MAX_NODES` may decide them), or no
  check ran. "At least one": other checks may have been cut otherwise. The text warning
  names the remedies.
- `relies_on_trusted_consistency` (#429): as in `classify --json`; not a give-up.
- `no_verdict` (#493): a probe ended in `NoVerdict` on an internal limit, likely a reasoner bug
  (see the `no_verdict` section): realize's own classification, an instance probe (anonymous
  individuals' included) or a #388 direct-types check. The probe took its sound default ("not an
  instance", or an unchecked pair), `incomplete` is set too, and the command exits 3 after
  printing this JSON. Not covered: the pseudo-model witness build (a stall there only disables
  the prune) and the #369 lazy consistency check.
- `saturation_only` (#539, no `schema_version` bump): the run was `realize --saturation-only`.
  Types come from the EL saturation closure alone, with no tableau probe, so a type may be
  MISSING with every other flag `false`, and an inconsistency the closure does not derive goes
  undetected (an inconsistent ontology entails every type). Every listed type is still
  entailed. `false` on a plain `realize`. The command also prints a stderr note.

`dropped` maps each axiom kind dropped at conversion to its count (empty when
nothing was dropped).

## `disjoint --json`

```json
{ "schema_version": 1, "incomplete": bool,
  "disjoint_classes": [[a_iri, b_iri], ...],
  "disjoint_object_properties": [[a_iri, b_iri], ...],
  "disjoint_data_properties": [[a_iri, b_iri], ...],
  "no_verdict": bool, "consistency_undetermined": bool,
  "relies_on_trusted_consistency": bool, "string_check_incomplete": u64,
  "structural_gaps": [kind, ...], "dropped": { kind: count } }
```

`dropped` (#579, no `schema_version` bump) = the axioms conversion dropped, by kind, as in
`classify --json`. `structural_gaps` (#389/#390) = the routes the structural property half
ignores; `object-dropped-axioms` / `data-dropped-axioms` (#579) are among them whenever
`dropped` is non-empty. The class half already reads the drop: `incomplete` follows
`completeness_guaranteed`, which is `false` when anything was dropped.

The property half decides the KB's consistency as `property-hierarchy` does (#739; see that
section): the cheap guard, then one bounded decision under `RUSTDL_PROPERTY_CONSISTENCY_MS`,
on an empty answer too. An inconsistency is an error (exit 1). `consistency_undetermined`
(#369, no `schema_version` bump) is `true` when that decision gave up, so the property half's
answer may be that of an inconsistent KB; `relies_on_trusted_consistency` (#739, no
`schema_version` bump) as in `property-hierarchy`; `string_check_incomplete` (#739 after #722
stage 3b, no bump) counts the string-language checks the property half's decision cut (the
class half reports its own through `incomplete`). `RUSTDL_PROPERTY_CONSISTENCY=0` restores
0.6's light route: the guard, then the wedge-only lazy check on a non-empty answer, whose give-up
sets `consistency_undetermined`. The class half reports through classify's own inconsistency
verdict.

`disjoint_classes` pairs (`a < b` by IRI, sorted, deduplicated) are entailed
disjoint named classes — `A ⊓ B` proven unsatisfiable, or told-disjoint
(`DisjointClasses`/`DisjointUnion`/etc.) — over satisfiable named classes
(`owl:Thing`/`owl:Nothing` and unsatisfiable classes are excluded).
`disjoint_object_properties` / `disjoint_data_properties` are STRUCTURAL only
(read directly off `DisjointObjectProperties`/`DisjointDataProperties` axioms;
no entailment probe, so they carry no incompleteness of their own).

`incomplete` = `true` iff a per-pair `C ⊓ D` probe timed out, OR the
class-hierarchy pass this query reuses to find the unsatisfiable/candidate
class set was not proven complete (`Classification::completeness_guaranteed()`
— `false` outside the `PureEl`/`Horn` fragment even when nothing timed out).
Sound under-approximation: `disjoint_classes` may be missing entailed pairs
whenever `incomplete` is `true`; it never reports a pair that isn't entailed.

## `property-hierarchy --json`

```json
{ "schema_version": 1, "incomplete": bool,
  "consistency_undetermined": bool, "relies_on_trusted_consistency": bool,
  "unencoded_chain_block_sats": u64,
  "object_properties": {
    "equivalent_groups": [[iri, ...], ...],
    "direct_subsumptions": [[sub_iri, sup_iri], ...]
  },
  "data_properties": {
    "equivalent_groups": [[iri, ...], ...],
    "direct_subsumptions": [[sub_iri, sup_iri], ...]
  },
  "structural_gaps": [kind, ...], "dropped": { kind: count }
}
```

Object/data property hierarchies as a STRUCTURAL closure over declared
properties: told + equivalent + inverse subsumption for object properties,
told + equivalent for data properties. No subsumption probe is run.
`equivalent_groups` lists each equivalence class (size ≥ 2, sorted);
`direct_subsumptions` are the Hasse edges between distinct groups
(`[sub_iri, sup_iri]`).

`incomplete` is always `false`: no subsumption probe runs, so no hierarchy edge can be
cut. It is not a completeness claim.

The ontology's consistency is decided after the cheap query guard (#732): one bounded
decision, as `consistent` makes it (the consistency wedge, #344's check of a data-counting
`Sat`, then the main tableau), under `RUSTDL_PROPERTY_CONSISTENCY_MS` (old name
`RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`, still read; default 2000 ms; `0` is unbounded). An inconsistent ontology is an error (`ontology is
inconsistent`, exit 1). `consistency_undetermined` is `true` when the decision gave up: the
hierarchy is kept, and may be that of an inconsistent ontology, where every property pair is
entailed. `relies_on_trusted_consistency` is `true` when the ontology was taken as consistent
on the consistency wedge's model alone, or on a main-tableau model that rested on a pair
block under unencoded role chains (#712), as `consistent --json` and `classify --json` report
it. `unencoded_chain_block_sats` is the #712 count, as in `consistent --json`.
`RUSTDL_PROPERTY_CONSISTENCY=0` (old name `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY`) skips the
decision (the guard alone, as before #732); `=report` runs it and prints its verdict on stderr without acting on it. The three
fields were added without a `schema_version` bump. The routes the structural closure ignores are listed in
`structural_gaps` (#389/#390), with `object-dropped-axioms` / `data-dropped-axioms`
whenever conversion dropped anything (#579), and with `object-rules` / `data-rules` where a
SWRL rule was applied and the ontology has a nominal or the universal role outside its
assertions (then a rule `r(?x,?y) -> s(?x,?y)` can entail `r ⊑ s`, which the closure misses).
`property-values` lists `data-rules` whenever a rule was applied, as a rule can add a data value. `dropped` (#579, no `schema_version`
bump) lists the drops by kind.

## `individuals --json`

```json
{ "schema_version": 1, "incomplete": bool,
  "consistency_undetermined": bool, "no_verdict": bool,
  "same_groups": [[iri, ...], ...],
  "different_pairs": [[a_iri, b_iri], ...],
  "dropped": { kind: count } }
```

`dropped` (#579, no `schema_version` bump) = the axioms conversion dropped, by kind, as in
`classify --json`.

`consistency_undetermined` was added in #369 without a `schema_version` bump;
see the `*-expr` section. Here it is set when a probe (not a told or
saturation-derived pair) merged or separated two individuals.

`same_groups` = entailed same-individual equivalence groups (size ≥ 2, each
sorted, outer list sorted) — seeded from asserted `SameIndividual` plus the
`ABox` saturator's derived functional-merge, extended by an
inconsistency-of-`KB ∪ {a≠b}` probe. `different_pairs` = entailed-distinct
pairs (`a < b` by IRI) — `a ≠ b` is only ever reported from a PROVEN
`{a} ⊓ {b}` unsatisfiability (no Unique Name Assumption), seeded from told
`DifferentIndividuals`/`AllDifferent`.

`incomplete` = `same_individuals`'s `incomplete() || different_individuals`'s
`incomplete()`. For `same_groups`: `true` iff conversion dropped an axiom (#579:
the seed is complete only for the converted axioms), or ANY pairwise extension
probe beyond the sound seed was consulted at all (even one that adds nothing) or
timed out. For `different_pairs`: `true` iff a pairwise `{a} ⊓ {b}` probe
timed out (or hit the deadline-free `NodeCap` safety net); it does not read
`dropped`, which is reported beside it. Sound
under-approximation in both directions: a reported group/pair is always
genuinely entailed; `incomplete` warns the set may be missing entailed
merges/distinctions.

## `property-values --json`

```json
{ "schema_version": 1, "incomplete": bool,
  "object_property_values": [[s_iri, p_iri, o_iri], ...],
  "data_property_values": [[s_iri, p_iri, lexical, datatype_iri, lang], ...],
  "consistency_undetermined": bool, "no_verdict": bool,
  "structural_gaps": [kind, ...], "dropped": { kind: count } }
```

`dropped` (#579, no `schema_version` bump) = the axioms conversion dropped, by kind, as in
`classify --json`. `structural_gaps` (#389/#390) = the routes the data half's passthrough
ignores; `data-dropped-axioms` (#579) is one of them, present whenever `dropped` is non-empty.

`consistency_undetermined` (#369 follow-up, no `schema_version` bump): the answer is non-empty
and the KB's consistency stayed undetermined (see the `*-expr` section). An inconsistency the
consistency wedge finds is an error (exit 1).

`object_property_values` = the sound `materialize_object_property_assertions`
seed (asserted + sub-property/inverse/symmetric/role-chain/transitive
closure, `ObjectHasValue` ground edges, `SameIndividual` folding — a Horn-only
fixpoint over named individuals) plus a BUDGETED, hard-bounded entailment
extension over the seed's own individual-pair neighborhood (never the full
`|individuals|² × |properties|` cross product). Where SWRL rules were applied, the assertions
these may entail are tried too, between any named individuals: each one is proved like the
others, at most 10,000 of them for at most a minute. `data_property_values` = a
pure structural passthrough over the inferred data-property-assertion closure
as 5-tuples (`[subject, property, lexical, datatype, lang]`, `lang` empty unless
the datatype is `rdf:langString`, #72); no entailment probe.

`incomplete` = object values' `incomplete() || data values`' `incomplete()`
(the latter is always `false`: the passthrough runs no probe to cut; what it
ignores is in `structural_gaps`). Object values' `incomplete` is `true` iff:
conversion dropped an axiom (#579: `dropped` non-empty; the whitelist sees only
converted axioms, and a dropped rule or unresolved `Import` can entail an
edge); OR the ontology contains an axiom outside `object_property_edge_complete`'s
whitelist — the sound over-approximation of the ABox saturator's OWN
genuinely edge-complete fragment (NOT `analyze_fragment`'s `PureEl`/`Horn`,
which measures a different engine — the classification wedge/EL-saturator —
and was found to under-report: a Horn-classified TBox can still contain a
conjunctive antecedent, e.g. `SubClassOf(A ⊓ B, C)`, that the ABox
saturator's own indexing silently drops in its entirety, missing an edge
while reporting complete); e.g. a conjunctive antecedent or a disjunctive
`ObjectHasValue` case-split can each entail an edge the seed never derives,
and the bounded extension has no candidate pair to even probe when that
happens; OR the bounded extension ran at all (even if it added nothing — the
extension is itself a non-exhaustive, seed-neighborhood-only policy); OR an
extension probe timed out. `false` is a genuine guarantee — every entailed
object-property edge over named individuals is included — and requires that
nothing was dropped, that every axiom is in the whitelist, AND that the seed alone was returned
(no extension candidates). Sound under-approximation: a
reported triple is always genuinely entailed (FP=0); `incomplete` warns real
edges may be missing.

## `justify --json`

```json
{ "schema_version": 1, "status": "entailed" | "not-entailed" | "unknown",
  "incomplete": bool, "no_verdict": bool, "depth_capped": bool, "data_values_undecided": bool,
  "enumeration_complete": bool, "minimal": bool, "laconic": bool,
  "relies_on_trusted_consistency": bool,
  "justifications": [ { "ofn": ofn_document } ],
  "universal_role_ordinary": bool, "data_case_split_risk": bool,
  "dropped": { "<axiom kind>": int } }
```

`status` is `"entailed"` iff `justifications` is non-empty (no query holds
without at least one justification). `"unknown"` (exit 3) means the top-level
entailment check gave up (#396), so `justifications` is empty but this is NOT a
non-entailment. `incomplete` means a probe gave up (the same meaning as in the
other query JSONs): either the top level
(`"unknown"`), or a probe inside the search. In that case every justification
still entails, `minimal` is `false` if a justification's own QuickXplain gave
up, and under `--all` `enumeration_complete` is `false`, since a pruned branch
may hide a justification. Added in #396 without a `schema_version` bump.
`depth_capped` (#574, no bump) = a check gave up and at least one instance check hit the
tableau's decision-depth limit, where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap does
not help and the deadline-free probe (`=0`) may; it implies `incomplete`, but not that the depth
cut caused the give-up. Only instance checks set it.
`data_values_undecided` (no bump) = a check stayed open because data values may need reasoning
by cases: a data property query (#917), or whether some of the axioms are consistent (#918),
where a larger `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS` can help. It implies `incomplete`.
`minimal` = every returned
justification is *guaranteed* minimal (`Justification::minimal_guaranteed`
across the whole saturator/tableau fragment the query resolved in — some
SROIQ-only entailments return a sound but not-provably-minimal axiom set,
e.g. `--all`-independent disjunctive derivations). Since #584 it is also `false`
for an `inconsistent` query (or `subclass owl:Thing owl:Nothing`) answered on the
saturation-only oracle (when the whole set's clash is saturation-detected;
`RUSTDL_JUSTIFY_SAT_ORACLE=0` turns it off), whose "not refuted" is no consistency
proof. `laconic` echoes the
`--laconic` flag (each justification's axioms are weakened to their
responsible fragment when set). `enumeration_complete` is `true` for the
default single-justification query; for `--all`, `false` when the
`--max` cap genuinely truncated the true set (probed via `max + 1`, so a
returned count that happens to equal `max` is not conflated with a cap), or
when a probe gave up during the search, or (#625) when a returned justification is not
guaranteed minimal: out of the EL/Horn fragment, or on the saturation-only oracle, a
"not entailed" may have pruned a branch, as `repair` reads it. Since #619 it is also
`false`, for the single-justification query too, when conversion dropped an axiom.

`dropped` (#619, no `schema_version` bump) maps each axiom kind conversion could not
represent to its count, as on the other surfaces (empty when nothing was dropped). The
search ran over the weaker ontology: a justification that needs a dropped axiom is
missing and `"not-entailed"` may be wrong, so with a drop `enumeration_complete` is
`false` (with or without `--all`). `minimal` is unaffected: a dropped axiom is in no justification found. The
command also prints a stderr warning. `universal_role_ordinary` (#543) and
`data_case_split_risk` (#589) are the flags of `classify --json`, unmasked.
For `justify`, `dropped` can also hold axioms that were dropped only in a check of the query,
because of the axioms added to ask it.

Each `justifications[i].ofn` is a **self-contained OFN ontology document** —
a fresh ontology holding exactly that justification's axioms (no more, no
fewer), written with the source ontology's prefixes so it re-parses
standalone. This is the shared rendering `prove --json`'s
`justification_fallback` and per-node `conclusion`/`axioms` reuse (see
below).

## `prove --json`

```json
{ "schema_version": 1, "entailed": bool,
  "status": "entailed" | "not-entailed" | "unknown", "incomplete": bool,
  "relies_on_trusted_consistency": bool,
  "kb_inconsistent": bool, "no_verdict": bool,
  "has_proof": bool,
  "proof_complete": bool | null,
  "proof_uses_non_source_axioms": bool | null,
  "proof": ProofNodeJson | null,
  "justification_fallback": ofn_document | null,
  "justification_minimal": bool | null,
  "universal_role_ordinary": bool, "data_case_split_risk": bool,
  "dropped": { "<axiom kind>": int } }
```

`dropped` (#619, no `schema_version` bump) maps each axiom kind conversion could not
represent to its count (empty when nothing was dropped): a proof that needs a dropped
axiom is missing and `"not-entailed"` may be wrong. The command also prints a stderr
warning. `universal_role_ordinary` (#543) and `data_case_split_risk` (#589) are the flags of
`classify --json`, unmasked.

```json
// ProofNodeJson
{ "conclusion": ofn_document, "rule": rule_name,
  "axioms": [ofn_document, ...], "axiom_missing": bool,
  "builtin_axioms": [ofn_document, ...],   // omitted when empty
  "derived_axioms": [ofn_document, ...],   // omitted when empty
  "premises": [ProofNodeJson, ...], "unproved_premises": [ofn_document, ...] }
```

Three shapes, mirroring `ProveEntailmentResult`:

- **Step-level EL proof** (entailment held by the EL saturation fragment):
  `entailed: true, has_proof: true`, `proof` is the recursively-built
  `ProofNode` tree rooted at the queried `SUB ⊑ SUP`, `justification_fallback:
  null` — except with `prove --json --source-fallback` (#594): when some step uses a
  non-source axiom (`proof_uses_non_source_axioms: true`: a step has `builtin_axioms`
  or `derived_axioms`), `justification_fallback` also
  carries a source-only justification of the same entailment (the search `justify`
  runs, under `prove`'s query node cap) with `justification_minimal`, for a consumer
  that shows source axioms only (the Protégé plugin shows it instead of the proof). If
  that search fails or finds none, the field stays `null` and a note goes to stderr;
  the proof, `incomplete` and the exit code are unchanged.
  `proof_uses_non_source_axioms` is `null` when there is no proof. Each node's `conclusion` is a one-axiom OFN document rendering that
  node's `DerivedFact` (`Sub(s,p)` → `SubClassOf(s p)`; `Exist(s,r,t)` →
  `SubClassOf(s ObjectSomeValuesFrom(r t))`; `Unsat(c)` → `SubClassOf(c
  owl:Nothing)`) — classes beyond the source vocabulary (Tseitin/marker/
  nominal-key/cardinality-key synthetics the saturator introduced) are
  expanded to their defining expression via the same `SyntheticDef` table the
  text `prove` renderer (`render_proof_with_defs`) uses, so the OFN is
  faithful, never fabricated. `rule` is the `ElRule`'s display name (e.g.
  `"ToldSubsumer"`, `"SubsumerTransitivity(fwd)"`). `axioms` are that step's
  cited source axioms, each its own one-axiom OFN document and each **a component
  of the source ontology as written** (#586; annotations dropped), so a consumer
  can look it up literally: the cited internal axiom is traced back to the source
  component conversion made it from (including the per-axiom rewrites and a long
  chain's decomposition), never reverse-rendered from conversion's normalised form.
  Empty for a step whose rule needs no axiom (reflexivity, transitivity, fact
  inheritance, the unsat propagations). `builtin_axioms` (#539) are axioms
  conversion added from the OWL semantics. `derived_axioms` (#586) are axioms a
  later conversion pass built from one or several source axioms (e.g. a datatype seed
  edge, a data-axiom pattern, the `≤1` GCI of a functional role), so no source axiom is
  their written form; they are rendered from the internal form and
  never listed in `axioms`. `axiom_missing` is `true` when the step's rule does
  apply an axiom but none was recorded for it. `premises` recurses; a leaf step has
  `premises: []`. `unproved_premises` lists, as one-axiom OFN documents,
  premises the step used whose own derivation was not recorded, so no
  sub-proof exists for them. `proof_complete` is `false` when any node has
  `axiom_missing` or a non-empty `unproved_premises`: the entailment still
  holds, but the cited axioms do not show every step. It is `null` when there
  is no step proof.
- **Justification fallback** (entailment holds, but not via the EL
  saturation fragment — SROIQ-only, e.g. genuine disjunctive/cardinality
  tableau reasoning): `entailed: true, has_proof: false`, `proof: null`,
  `justification_fallback` is the axiom-level justification's OFN document
  (may be empty-axioms if none could be found; `incomplete` is then `true`).
- **Not entailed**: `entailed: false, has_proof: false`, `proof: null,
  justification_fallback: null`.

`status` and `incomplete` were added in #402, without a `schema_version` bump.
`status` is `"entailed"` for both entailed shapes. It is `"unknown"` (exit 3)
when the subsumption check gave up (the node cap), in which case the payload has
the not-entailed shape, so `entailed: false` is NOT a non-entailment: read
`status`. `incomplete` means a reasoner check gave up, as in the other query
JSONs. That is the top level (`"unknown"`), or the justification fallback (the
justification may not be minimal, or none was found for an entailment that
holds). `prove` runs under the single-query node cap (`RUSTDL_QUERY_MAX_NODES`,
default 500000), like `subclass` and `explain`.

`relies_on_trusted_consistency` was added in #401, also without a bump. It is
`true` only with `status: "not-entailed"`, when that answer was reached without
the `ABox` (no nominals, so the `ABox` cannot change it on a consistent KB) and
the consistency verdict rests on a trusted wedge `Sat` rather than a
main-tableau model. It is not a give-up and does not set `incomplete`.

`kb_inconsistent` was added in #428, also without a bump. It is `true` when the
ontology was found inconsistent: by the named class queries' guard (before the
step proof), or by the #369 lazy check after the entailment held. The entailment
then holds vacuously, the payload has the justification-fallback shape, and since
#456 `justification_fallback` is the inconsistency core: the minimal inconsistent
subset `rustdl justify <file> inconsistent` searches for (`prove` runs it under its own
node cap, so a give-up can leave a different, still inconsistent, set; and since #584
`justification_minimal` is `false` when that search ran on the saturation-only oracle). It is minimal for the
inconsistency, not for `SUB ⊑ SUP`; a smaller set entailing `SUB ⊑ SUP` by
ordinary reasoning is not sought. If the core search finds none, the fallback has
no axioms and `incomplete` is `true`. `false` is not a proof of consistency.

## `sat-expr --json`, `subclass-expr --json`, `instances-expr --json`

```json
{ "schema_version": 1, "incomplete": bool, "completeness_guaranteed": bool,
  "relies_on_trusted_consistency": bool, "consistency_undetermined": bool,
  "no_verdict": bool, "satisfiable": bool }                          // sat-expr
{ "schema_version": 1, "incomplete": bool, "completeness_guaranteed": bool,
  "relies_on_trusted_consistency": bool, "consistency_undetermined": bool,
  "no_verdict": bool, "entailed": bool }                             // subclass-expr
{ "schema_version": 1, "incomplete": bool, "completeness_guaranteed": bool,
  "consistency_undetermined": bool, "no_verdict": bool, "depth_capped": bool,
  "instances": [iri] }                                               // instances-expr
```

- `incomplete`: a probe gave up (node cap; for `instances-expr` also the per-probe deadline or
  depth limit), as in the other query JSONs. `sat-expr`/`subclass-expr` then report the sound
  direction (`satisfiable: true` / `entailed: false`) and **exit 3**; `instances-expr` lists the
  members it proved (sound, possibly short) and exits 0. Until package 2's prerequisite this was
  also `true` whenever the ontology was not pure EL; that is now `completeness_guaranteed`.
- `depth_capped` (`instances-expr` only, #574): at least one cut instance probe hit the tableau's
  decision-depth limit; implies `incomplete`. A larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node
  cap does not help; the deadline-free probe (`=0`) may. Under `--json` the cut warning is also
  printed on stderr since #574.
- `completeness_guaranteed`: the answer is guaranteed complete: answered on the pure-EL fast path
  (`instances-expr`: the realize saturation fast path) and nothing gave up. `false` means a
  "satisfiable" / "not entailed" / member list is not proven complete, not that it is wrong (the
  meaning `classify --json` uses).
- `relies_on_trusted_consistency` (#401): see the `prove --json` note above.
- `consistency_undetermined` (#369; `instances-expr` since #419, `sat-expr` /
  `subclass-expr` since the follow-up; added without a `schema_version` bump): set only on a
  positive answer (`satisfiable: false`, `entailed: true`, or a probe found a member, anonymous
  members included, so `instances` may be empty) when the KB's consistency stayed undetermined:
  the consistency wedge stalled or ran out of budget (`RUSTDL_QUERY_LAZY_CONSISTENCY_MS`, default
  2000, for `sat-expr` / `subclass-expr`), and the main-tableau tail
  (`RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1`) is off by default. On an ontology with no individual
  (#457), an answer the main tableau found runs that tail by default (`RUSTDL_QUERY_NO_SEED_TAIL`)
  and sets the field when it is cut; a told, saturation or query-wedge answer is not checked and
  never sets it (`docs/known-limitations/tbox-only-inconsistency-light-route.md`). On an
  inconsistent KB every such answer holds vacuously, so the answer is then not known to be more
  than that. Not a give-up; does not set `incomplete`.
- `no_verdict` (#462; `instances-expr` since #493): see the `no_verdict` section above. On
  `instances-expr` the listed members are kept (sound, possibly short), `incomplete` is set, and the
  command exits 3 after printing the JSON.
- All three run under the single-query node cap (`RUSTDL_QUERY_MAX_NODES`, default 500000). On an
  inconsistent KB all three error (`Inconsistent`, exit 1) instead of printing JSON. Since #369
  that includes an inconsistency only the consistency wedge finds, checked after a positive
  answer.
