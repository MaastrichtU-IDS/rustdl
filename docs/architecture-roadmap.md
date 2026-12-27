# Architecture roadmap

Updated 2026-12-27, after 0.8.3. The previous version, written in May 2026, is archived in
[`architecture-roadmap-2026-05.md`](architecture-roadmap-2026-05.md).

This page says what to work on next and how to tell when it is done. The order is a proposal by
the project manager. A change of a default or a release still needs the maintainer's decision.

## Where rustdl stands

The latest full run classified all 1,920 files of the ORE sample with the build that became 0.8.3
(`3451e2cc`), one thread per file, at the default budgets. The table predates the changes listed
under priorities 0 and 1. A new full run comes with the next release.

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
   (reflexive roles) are closed. [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892) (rules hidden behind a blocked node)
   and part of [#674](https://github.com/MaastrichtU-IDS/rustdl/issues/674) (role chains) are open. The shapes reported
   in [#661](https://github.com/MaastrichtU-IDS/rustdl/issues/661) are fixed and it is closed, but its cause remains:
   the wedge's model is still not checked. Fixing one shape at a time works, but does not show that
   no other shape is left.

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
- **Next:** first a signal for these cases, measured on real ontologies. A fix only if real
  ontologies are affected: on 706 ORE files none of these fixes changed an answer.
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

**What comes next:** for the files with very many classes, the open question is how to run fewer
class tests, not faster ones. An investigation is counting for how many classes the saturation
result is already complete, and under which condition a test can be skipped safely.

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
3. Indexed checking. **In progress**, starting with a measurement of whether checking is slow at
   all.
4. Incremental and compact SAT encoding.
5. Reuse of checked models across classes and elements.
6. Witness-aware rules for inverse roles and inverse chains.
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
| 0. Signal for [#892](https://github.com/MaastrichtU-IDS/rustdl/issues/892) | now | other changes to `hyper.rs` |
| 1. Fewer class tests | now | other changes to `classify.rs`; other timing runs on the same machine |
| 2. Indexed checking (item 3) | in progress | other changes to the finite-model code |
| 2. Items 4 and 5 | after item 3 | other changes to the finite-model code |
| 2. Inverse-role rules (item 6) | now | other changes to saturation |
| 2. Scheduling (item 7) | after items 1 to 5 | other changes to `classify.rs` |
| 3. Assurance | now | nothing |
| 4. Incremental, beyond EL | after the checker lands | 2, item 5 (shared model storage) |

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
