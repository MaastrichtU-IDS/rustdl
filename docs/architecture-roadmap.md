# Architecture roadmap

Updated 2026-12-30, after 0.8.3. The previous version, written in May 2026, is archived in
[`architecture-roadmap-2026-05.md`](architecture-roadmap-2026-05.md).

This page says what to work on next and how to tell when it is done. The order is a proposal by
the project manager. A change of a default or a release still needs the maintainer's decision.

## Where rustdl stands

The latest full run classified all 1,920 files of the ORE sample with the build that became 0.8.3
(`3451e2cc`), one thread per file, at the default budgets. The table predates the changes listed
under priorities 0 and 1 and under [2026-12-28 to 30](#2026-12-28-to-30-rules-saturation-shared-model-and-checks). A new full run comes with the next release.

| Outcome | Files |
|---|---:|
| Classified, with the completeness guarantee | 559 |
| Classified, nothing cut, but no guarantee | 1,135 |
| Classified, and the output says something was cut (`incomplete`) | 76 |
| No answer within the run's time limit | 142 |
| Rejected on input: 7 for an invalid IRI, 1 for nesting that is too deep | 8 |

Every file that both 0.8.2 and this build answered has the same content, at the same total CPU time. The number
of `incomplete` files varies with machine load.

Three gaps follow from this table:

1. **Unproven answers are the largest gap.** For 1,135 files rustdl finishes without cutting
   anything, yet cannot promise that no subsumption is missing. This does not mean that something
   is missing. The hypertableau (the "wedge") reports "satisfiable" and rustdl trusts that without
   checking the model. See
   [wedge-trusted-sat-not-validated](known-limitations/wedge-trusted-sat-not-validated.md).
2. **142 files got no answer in that run.** They are now sorted by where they spend their time
   (priority 1). Most are in the wedge's main search.
3. **The wedge can still miss things without knowing it.**
   [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) (a constraint that arrives late) and [#883](https://github.com/MaastrichtU-IDS/rustdl/issues/883)
   (reflexive roles) are closed, and so is [#902](https://github.com/MaastrichtU-IDS/rustdl/issues/902) (inverse roles, fixed by
   [#904](https://github.com/MaastrichtU-IDS/rustdl/pull/904)). [#896](https://github.com/MaastrichtU-IDS/rustdl/issues/896) (a subsumption through a chain of inverse predecessors), [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892) (rules hidden behind a blocked node)
   and part of [#674](https://github.com/MaastrichtU-IDS/rustdl/issues/674) (role chains) are open. The shapes reported
   in [#661](https://github.com/MaastrichtU-IDS/rustdl/issues/661) are fixed and it is closed, but its cause remains:
   until 0.9.0 the wedge's model was not checked by default. Now it is, but a model that the check
   cannot judge is still trusted. Fixing one shape at a time works, but does not show that
   no other shape is left.

## 2026-12-28 to 30: rules, saturation, shared model and checks

### Merged since 2026-12-27

| PR | What | Default |
|---|---|---|
| [#895](https://github.com/MaastrichtU-IDS/rustdl/pull/895) | The finite-model checker indexes the model once. On two ORE files the check went from 21–33% of the measured phases to 4–5%. | on (finite-model command only) |
| [#897](https://github.com/MaastrichtU-IDS/rustdl/pull/897) | The finite-model search encodes only what the query can reach. 210 instead of 197 of 215 queries give a checked model within 60 s. | on (finite-model command only) |
| [#898](https://github.com/MaastrichtU-IDS/rustdl/pull/898) | `classify` skips classes whose saturation result is proved complete. `ore_ont_4208`: 401 to 55 CPU-s, same content. | off: `RUSTDL_SKIP_PROVEN_SEARCHES=1` |
| [#899](https://github.com/MaastrichtU-IDS/rustdl/pull/899) | `classify` does not trust a wedge model that fails the block check. It finds the miss in [#896](https://github.com/MaastrichtU-IDS/rustdl/issues/896). On 902 ORE files: same answers, CPU +8%, two files newly `incomplete`. | on since 0.9.0 (`RUSTDL_WEDGE_DISTRUST_INVALID=0`: off) |
| [#901](https://github.com/MaastrichtU-IDS/rustdl/pull/901) | One finite model for all classes, checked against the source axioms (`rustdl shared-model`). | hidden diagnostic |
| [#903](https://github.com/MaastrichtU-IDS/rustdl/pull/903) | `classify` takes non-subsumptions from that model. | on since the version after 0.9.0 (`RUSTDL_SHARED_MODEL=0`: off) |
| [#904](https://github.com/MaastrichtU-IDS/rustdl/pull/904) | Fixes [#902](https://github.com/MaastrichtU-IDS/rustdl/issues/902): an inconsistency through an inverse role over two or more edges was missed. GALEN CPU 8.3 to 6.5 s. | on |
| [#905](https://github.com/MaastrichtU-IDS/rustdl/pull/905) | SWRL rules are read and applied as DL-safe rules. Built-in atoms and shared data variables are still dropped, and reported. | on |
| [#907](https://github.com/MaastrichtU-IDS/rustdl/pull/907) | The shared model works in batches and proves classes empty. Full Uberon without its three `ObjectOneOf` axioms, in the `shared-model` command: 7,356 CPU-s, 2.1 GB, 25,916 of 26,739 classes certified, 352 of the 495 empty classes proved, no conflict with KM. | on since the version after 0.9.0 (`RUSTDL_SHARED_MODEL=0`: off) |
| [#908](https://github.com/MaastrichtU-IDS/rustdl/pull/908) | The saturation engine follows inverse roles. | on in `classify` and `consistent` since the version after 0.9.0 (`RUSTDL_SAT_INVERSE=1`: every command, `=0`: off) |
| [#909](https://github.com/MaastrichtU-IDS/rustdl/pull/909) | Nested exact cardinalities no longer take exponential time and memory ([#900](https://github.com/MaastrichtU-IDS/rustdl/issues/900), closed). | on |
| [#910](https://github.com/MaastrichtU-IDS/rustdl/pull/910) | The check of [#899](https://github.com/MaastrichtU-IDS/rustdl/pull/899) is much cheaper on most files and can repair a model that has invalid blocks. Also fixes a miss with data-value counting. | on |
| [#911](https://github.com/MaastrichtU-IDS/rustdl/pull/911) | The saturation engine rules out members of a union by cases. | off: `RUSTDL_SAT_UNION=1` (turns on the inverse roles too) |
| [#912](https://github.com/MaastrichtU-IDS/rustdl/pull/912) | The saturation engine no longer loses answers when unions share a helper class, and reads `DisjointUnion`. | on |
| [#913](https://github.com/MaastrichtU-IDS/rustdl/pull/913) | Better choices when building the shared model. `ore_ont_1066` finishes. | on since the version after 0.9.0 (`RUSTDL_SHARED_MODEL=0`: off) |
| [#914](https://github.com/MaastrichtU-IDS/rustdl/pull/914) | Optional check for hypertableau models that leave part of the ontology unread. The main tableau also applies the rules that follow from a data value that a count demands, and `data_case_split_risk` is raised in more cases. | check: `RUSTDL_WEDGE_DISTRUST_GAPS=1`; the rest: on |
| [#916](https://github.com/MaastrichtU-IDS/rustdl/pull/916) | Fixes [#915](https://github.com/MaastrichtU-IDS/rustdl/issues/915), a wrong answer in released versions: axioms about `owl:Thing` also reached data values. | on |
| [#919](https://github.com/MaastrichtU-IDS/rustdl/pull/919) | The saturation engine counts successors against an at-most bound and uses what all members of a union have in common. With `RUSTDL_SAT_UNION=1` it is complete on Uberon. | rules: on; unions by cases: `RUSTDL_SAT_UNION=1` |
| [#920](https://github.com/MaastrichtU-IDS/rustdl/pull/920) | `justify` and `repair` answered data property queries by testing the value 0 only ([#917](https://github.com/MaastrichtU-IDS/rustdl/issues/917)). Smaller fixes to `individuals` and the JSON. | on |
| [#921](https://github.com/MaastrichtU-IDS/rustdl/pull/921) | RDF/XML: definitions in the OWL 1 style are read when the class is typed only `rdfs:Class` or not typed. A cut-off file is an error. Part of [#775](https://github.com/MaastrichtU-IDS/rustdl/issues/775); the two ontologies of the report were not tested. | on |
| [#922](https://github.com/MaastrichtU-IDS/rustdl/pull/922) | `consistent`, `classify` and `realize` check a "consistent" on the main tableau when data ranges may need reasoning by cases, for at most 1 s ([#918](https://github.com/MaastrichtU-IDS/rustdl/issues/918)). | on |
| [#924](https://github.com/MaastrichtU-IDS/rustdl/pull/924) | `justify` and `repair` see an inconsistency that comes from a SWRL rule ([#923](https://github.com/MaastrichtU-IDS/rustdl/issues/923)). Only unreleased code was affected. | on |

Shared model, CPU seconds with the flag off and on, as measured in [#903](https://github.com/MaastrichtU-IDS/rustdl/pull/903) on a busy host:

| File | Off | On |
|---|---:|---:|
| GALEN | 10.9 | 5.4 |
| wine (the model is not used) | 2.2 | 2.2 |
| `ore_ont_16444` | 529, `incomplete` | 24, complete |
| `ore_ont_4208` | 401, `incomplete` | 188, complete |

It needs an ontology without data axioms, `ObjectHasValue` and `SameIndividual`.

**On by default since the version after 0.9.0:** the shared model and the inverse roles in saturation
(`RUSTDL_SHARED_MODEL=0` and `RUSTDL_SAT_INVERSE=0` turn them off). The inverse roles are on in `classify` and
`consistent` only, since the other commands would pay for them in every query (`=1`: in all). Full run over the 1,920 ORE files
at main `128ae278`, `classify --json`, 60 s and 8 GB per file: 1,822 files answered instead of 1,777, none
lost, and 4,560 instead of 4,925 CPU-s on the 1,777. Of the 45 new answers 42 equal those of Konclude
and KM, two have no answer to compare with, and `ore_ont_1508` misses 5 subsumptions and says
`incomplete`. Beyond those 60 s, `ore_ont_11085` was lost (171 CPU-s without the model, unfinished at 450
with it), so building the model now has a time limit (`RUSTDL_SHARED_MODEL_MAX_MS`), and it takes
234 CPU-s with the same number of subsumptions.

**On by default since 0.9.0:** the check of the wedge's models
(`RUSTDL_WEDGE_DISTRUST_INVALID=0` turns it off). It finds the misses of [#896](https://github.com/MaastrichtU-IDS/rustdl/issues/896). On all 1,920 ORE
files `classify` gave the same answers for 3.3% more CPU; 5 files had invalid models, and 3 that
took 50 to 55 s passed the 60 s limit. `consistent` gave the same verdict on all 1,816 files that
finish within 30 s with and without the check (CPU +1.4%), and `realize` the same answers on the
312 of 384 files that finish in both (CPU +1.0%).

**Open:** [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892). Models that the check cannot judge (non-star clause bodies, nominals, the universal
role) are still trusted, which was so in 395 of the 1,777 files that finished. Since then a wrong
model is also found beside a nominal, unless it is wrong only in what copies add to the individual.
One axiom that reads two steps at once is still enough to leave every blocked model of the ontology
unjudged, also where the wrong step has nothing to do with it. Checking the other clauses there
finds the misses too, but the first try took 2.5 times the CPU on such ORE files: nearly all
failures seen were role-chain states that a copy owes its parent.
`RUSTDL_WEDGE_DISTRUST_INVALID=2` settles most of the first kind.

`RUSTDL_WEDGE_DEEP_BODIES=1` (off by default) closes most of this. It checks such a model on the
unravelling, adds the classes that are missing and checks again. On 2,772 random files with a deep body
or a nominal and a HermiT answer the files with a silent miss went from 134 to 3, and on 1,000 files with
deep bodies only from 61 to 0, without a false answer. The 3 have another cause: an individual that
is absent from the graph of the class (`wedge_abox_blind`). On 395 ORE files the flag costs 4% CPU and
changes no answer. GALEN takes 4.8 instead of 3.5 CPU-s, with the same answers.

[#914](https://github.com/MaastrichtU-IDS/rustdl/pull/914) adds a stricter setting. With `RUSTDL_WEDGE_DISTRUST_GAPS=3`, models that touch
something the hypertableau leaves out, and models the check cannot judge, go to the main tableau
too. On random files against HermiT (three sets), the default check alone left
320 files with a miss and no signal, and with `GAPS=3` as well none. On 902 ORE files no setting
gained an answer. Alone it cost 3% more CPU and left about 10% of the files `incomplete`; with
`GAPS=3` about 39% were `incomplete`, at about 15% more CPU (measured before the last speed-up).

### Uberon (release 2026-11-05)

Measured on 2026-12-27. rustdl's default `classify` gave no answer on full Uberon in runs of about
two minutes. Its saturation engine alone (`--saturation-only`) answers, and misses, against KM's
answer, **169
subsumptions and 495 unsatisfiable classes**. HermiT confirmed all of them on small axiom subsets.
No proof uses the SWRL rules or an individual.
Rules that are now always on ([#919](https://github.com/MaastrichtU-IDS/rustdl/pull/919)) recover 4 of the subsumptions by default.

`classify --saturation-only` on full Uberon now, against KM's 327,750 subsumptions and 495 empty
classes ([#919](https://github.com/MaastrichtU-IDS/rustdl/pull/919), one run each):

| | `RUSTDL_SAT_INVERSE=0` | default | `RUSTDL_SAT_UNION=1` |
|---|---:|---:|---:|
| missing of the subsumptions | 165 | 117 | 0 |
| missing of the empty classes | 495 | 134 | 0 |
| not in KM | 0 | 0 | 0 |
| CPU-s | 48 | 376 | 465 |
| memory, GB | 0.4 | 2.9 | 3.1 |

So the saturation engine matches KM on full Uberon with the union option. That is agreement with
KM, not a proof that nothing is missing. The default `classify` does not use that option. Making
`RUSTDL_SAT_UNION=1` a default needs the full ORE run.

### Comparison with KM

KM v2.1.3 (released 2026-12-27), one run at a time, 3 cores, 900 s limit. Where both reasoners
finish, the answers are the same. KM v1.7.0 gave the same answers on the first four files and did
not finish the last. The times are CPU
seconds on a busy machine; rustdl's come from other runs, so read them as rough.

| File | Subsumption pairs | KM v2.1.3 | rustdl, `RUSTDL_SHARED_MODEL=0` | rustdl, `RUSTDL_SHARED_MODEL=1` |
|---|---:|---:|---:|---:|
| GALEN | 28,007 | 1.6 | 7.7 | 4.3 |
| wine | 653 | 1.0 | 2.2 | 2.1 |
| `ore_ont_16444` | 1,189,232 | 11 | 529, `incomplete` | 24 |
| `ore_ont_4208` | 372,314 | 23 | 401, `incomplete` | 188 |
| `ore_ont_1066` | 141,380 | 120 | not done | 55 with `RUSTDL_SAT_INVERSE=1` as well |

`ore_ont_1066` (measured on 2026-12-29) has definitions by exact cardinalities. The shared model
now decides them, and with inverse roles in saturation the answer is KM's pair by pair, with nothing
cut. Without the inverse roles it takes 51 CPU seconds and misses 66 pairs, with `incomplete` set.
The two flags work well together, but neither turns the other on. Of a union, the model tries the
first and the last member and up to four between them, not every member of a longer one.

On full Uberon without its three `ObjectOneOf` axioms, the `shared-model` command now takes 6,535 CPU
seconds instead of 7,356 (one run each) and certifies 25,975 of 26,739 classes instead of 25,916. It
proves the same 352 empty classes.

Neither KM version finished the Uberon human view, `ore_ont_11553`, `11196` or `15695` in 900 s.
rustdl classifies the human view with the shared model in 170 CPU seconds (one run), with 99 pairs left open.
KM v2.1.3 did not finish full Uberon in 900 s; its author's run with an unreleased build took
8,988 s and about 180 GB. That run was not repeated here. KM 2.1.4 did not finish full Uberon
within 36 to 40 GB on this machine, in 5 runs.

## Rules for all work below

- An invented subsumption is the worst failure. A miss is acceptable only if the output signals it.
- Only an independently checked model can prove that something does **not** follow. The check
  covers the original ontology and the query, not the preprocessed form.
- Finding no model up to some size proves nothing. Neither does a timeout or an unsupported axiom.
- If excluding several parents together fails, that says nothing about any one of them.
- No optimisation may turn an incomplete result into one that looks complete.
- New machinery starts switched off. Changing a default needs the full ORE run and the soundness
  checks.

## Priorities

### 0. Finish the open correctness work

**Done**, except for what moved to [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892).

- **Merged:** [#877](https://github.com/MaastrichtU-IDS/rustdl/pull/877), [#880](https://github.com/MaastrichtU-IDS/rustdl/pull/880), [#881](https://github.com/MaastrichtU-IDS/rustdl/pull/881) and [#886](https://github.com/MaastrichtU-IDS/rustdl/pull/886).
  Every file reported in [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) is now found, and
  [#883](https://github.com/MaastrichtU-IDS/rustdl/issues/883) is fixed. Both are closed.
  [#891](https://github.com/MaastrichtU-IDS/rustdl/pull/891) makes `--pair-timeout-ms 0` really unlimited.
- **Still missed silently** ([#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892)): rules with a class premise three or more steps
  deep, rules whose premise names only a role, and some rarer shapes. The list is in
  [blocking-obligations](assurance/blocking-obligations.md).
- **Check, on by default since 0.9.0:** [#899](https://github.com/MaastrichtU-IDS/rustdl/pull/899) finds many related misses, but not these two kinds; they need `RUSTDL_WEDGE_DISTRUST_INVALID=2` or `RUSTDL_WEDGE_DISTRUST_GAPS=3` (see
  [2026-12-28 to 30](#2026-12-28-to-30-rules-saturation-shared-model-and-checks)), and [#910](https://github.com/MaastrichtU-IDS/rustdl/pull/910) makes it cheaper.
- **Next:** by default, first a signal for these cases, measured on real ontologies. A fix only if
  real ontologies are affected: on 706 ORE files none of the earlier fixes changed an answer.
- **GALEN cost:** the median was 9.6 s before [#886](https://github.com/MaastrichtU-IDS/rustdl/pull/886) and [#889](https://github.com/MaastrichtU-IDS/rustdl/pull/889). On `main` with [#886](https://github.com/MaastrichtU-IDS/rustdl/pull/886),
  [#889](https://github.com/MaastrichtU-IDS/rustdl/pull/889) and [#891](https://github.com/MaastrichtU-IDS/rustdl/pull/891) it was 7.9 s, and with [#890](https://github.com/MaastrichtU-IDS/rustdl/pull/890) 7.6 s. These were measured at different
  times, so they are only indicative.

### 1. Sort the 142 timeouts by cause

**Done for the cause.** A CPU profile covered the last 40% of a 60 s run of each file, on `main`
at `375fe5e3`. Which other reasoners finish each file is not yet recorded.

| Where the time goes | Files |
|---|---:|
| Main search (the wedge) | 96 |
| Saturation | about 28 |
| Classification bookkeeping | 7 |
| Reading files over 470 MB | 5 |
| Copying the concept pool | 4 |
| Unclear | 2 |

Speed work since the profile:

- [#889](https://github.com/MaastrichtU-IDS/rustdl/pull/889) skips class pairs that are already ruled out, and reuses the concept pool. 7 more
  files finish within 60 s.
- [#890](https://github.com/MaastrichtU-IDS/rustdl/pull/890) makes saturation faster on large files, up to 8 times. Only 1 more file finishes,
  because the search after saturation is now the limit.
- [#893](https://github.com/MaastrichtU-IDS/rustdl/pull/893) looks up, instead of listing, 141 million pairs of classes that force
  different individuals on a functional role. `ore_ont_10621` and `ore_ont_11270`
  no longer run out of memory at 8 GB, but they still run out of time.

The 96 wedge files were investigated further. Only 16 were examined closely, with single runs, so
confidence is low to medium.

| Pattern in the wedge | Files (about) |
|---|---:|
| 30,000 or more classes, and too many cheap class tests | 32 |
| The same witness expansion, repeated | 31 |
| Heavy branching | 15 |
| Dominated by joins | 8 |
| Unresolved | 10 |

Three experiments did not pay off:

- Switching off back-folding saved 25 s and 17 s on equal prefixes of the work for `ore_ont_10140`
  and `ore_ont_4208`, but recovered no file.
- Remembering the filler closure made `ore_ont_6134` and `ore_ont_13276` faster but `ore_ont_9944`
  slower. It recovered none of 4 files.
- Dropping the reseed verification recovered none of 6 files, and would lose clash checks.

One idea remains: index the conjunction matching in rule firing and back-folding. It is a large
change, it risks missed matches, and there is no reliable estimate of the files it would recover.
**Decision: not now.**

**Fewer class tests:** for the files with very many classes, the question was how to run fewer
class tests, not faster ones. Two opt-in answers are merged: skipping classes whose saturation
result is proved complete ([#898](https://github.com/MaastrichtU-IDS/rustdl/pull/898)), and the shared model ([#903](https://github.com/MaastrichtU-IDS/rustdl/pull/903)). See
[2026-12-28 to 30](#2026-12-28-to-30-rules-saturation-shared-model-and-checks).

### 2. Prove "satisfiable" answers instead of trusting them

This addresses the 1,135 files without a guarantee. The starting point was the research branch
`codex/verified-finite-fallback`, which searches for small finite models and checks each one
against the original axioms. It is experimental, switched off and based on an older `main`. See the
[hand-off audit](https://github.com/MaastrichtU-IDS/rustdl/blob/docs/handoff-audit-2026-12-26/docs/handoff-audit-2026-12-26/README.md).
The four main test ontologies are still incomplete with it.

It lands as small pull requests, extracted from current `main`. The merged part is the
`rustdl finite-model` command, described in [finite-model.md](finite-model.md).

1. Bounded model search and the independent checker. **Merged** ([#885](https://github.com/MaastrichtU-IDS/rustdl/pull/885)).
2. Regression fixtures and certificate validation. **Merged** ([#888](https://github.com/MaastrichtU-IDS/rustdl/pull/888)).
3. Indexed checking. **Merged** ([#895](https://github.com/MaastrichtU-IDS/rustdl/pull/895)).
4. Incremental and compact SAT encoding. A compact encoding is **merged** ([#897](https://github.com/MaastrichtU-IDS/rustdl/pull/897)).
5. Reuse of checked models across classes and elements. One shared model for all classes is
   **merged**, off by default ([#901](https://github.com/MaastrichtU-IDS/rustdl/pull/901), [#903](https://github.com/MaastrichtU-IDS/rustdl/pull/903)).
6. Witness-aware rules for inverse roles and inverse chains. The saturation engine has since
   gained inverse roles through contexts, off by default ([#908](https://github.com/MaastrichtU-IDS/rustdl/pull/908)). Whether that covers this item is not
   checked.
7. Scheduling, adaptive sizes and budgets.

Items 1 to 5 follow each other. Item 6 does not need them and can go in parallel, but it adds new
positive conclusions, so it needs its own soundness review. Item 7 is still research: the search
now relies on many short time limits, and these should become fixed amounts of work. The branch
also changed how saturation stores its results, even when switched off. That part was a separate
pull request, [#890](https://github.com/MaastrichtU-IDS/rustdl/pull/890), now merged.

- **Limits:** some satisfiable classes have only infinite models, and some finite models are too
  large to find. This will reduce the 1,135, not remove it. The general argument for when a
  blocked graph gives a model is a separate task, in
  [blocking-obligations](assurance/blocking-obligations.md).
- **The programme is done when:** the guarantee covers measurably more ORE files, with no
  invented subsumption and no loss of answers at the default budgets.

### 3. Finish the assurance programme ([#363](https://github.com/MaastrichtU-IDS/rustdl/issues/363))

- **In place:** the [completeness ledger](assurance/completeness-guarantee-ledger.md), the
  [query-surface ledger](assurance/query-surface-ledger.md), the list of
  [oracle defects](assurance/oracle-defects.md), and the soundness and mutation checks in CI.
- **Open:** no general proof exists for either tableau engine. The model checker of priority 2
  also serves as a referee where HermiT and Konclude disagree.
- **Done when:** each work package in #363 is closed, or has a written reason for staying open.

### 4. Incremental classification ([#777](https://github.com/MaastrichtU-IDS/rustdl/issues/777))

- **Shipped in 0.8.0, experimental:** after additions and removals, rustdl reuses results that the
  edit cannot affect. It works for a limited EL-style fragment and rebuilds in all other cases. It is
  available as `rustdl incremental` and as an option in the Protégé plugin.
- **Goal:** reuse results outside that fragment as well.
- **Depends on:** the checker in priority 2, for reusing models. A model may be reused only if it is
  checked against the edited ontology.
- **Done when:** a random sequence of edits always gives the same content as a fresh
  classification, and typical edits outside the EL-style fragment are measurably faster.

### 5. Known slow spots

- [#674](https://github.com/MaastrichtU-IDS/rustdl/issues/674): expensive pair tests, and shapes
  where the role-chain encoding falls back.
- [#561](https://github.com/MaastrichtU-IDS/rustdl/issues/561): the cardinality rule on
  `ore_ont_9012`. Three attempts showed
  [no gain](known-limitations/max-qualifier-cover-cost-ore-9012.md).
- Other speed work follows the causes recorded under priority 1.

## What can run in parallel

| Work | Can start | Conflicts with |
|---|---|---|
| 0. Default signal for [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892) | now | other changes to `hyper.rs` |
| 1. Fewer class tests | now | other changes to `classify.rs`; other timing runs on the same machine |
| 2. The rest of items 4 and 5 | now | other changes to the finite-model and shared-model code |
| 2. Inverse-role rules (item 6) | now | other changes to saturation |
| 2. Scheduling (item 7) | after items 1 to 5 | other changes to `classify.rs` |
| 3. Assurance | now | nothing |
| 4. Incremental, beyond EL | now (the checker has landed) | 2, item 5 (shared model storage) |

Only one series at a time should change deadlines, `incomplete` reporting or candidate order in
`classify.rs`.

## Before proposing something new

Many ideas have been measured and rejected. Check these first:

- [`hypertableau-dead-ends.md`](hypertableau-dead-ends.md): 21 rejected or closed directions.
- [`claude-md-history.md`](claude-md-history.md): search by flag or ontology name.
- [`architecture-roadmap-2026-05.md`](architecture-roadmap-2026-05.md): the May levers. Lazy
  unfolding and the hypertableau shipped. Ordering disjuncts by frequency (MOMS) was reverted.
  Its diagnosis that blocking never fires no longer holds.
- Closed attempts at chain blocking: #822, #833 and #834.
- The three wedge speed experiments under priority 1: back-folding off, a remembered filler
  closure, and no reseed verification.

## Keeping this page current

Update it after each release and whenever a priority finishes. Take the first table from a new
full ORE run, and check any "open" claim against current `main` before planning on it.
