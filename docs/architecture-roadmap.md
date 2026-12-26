# Architecture roadmap

Updated 2026-12-26, after 0.8.3. The previous version, written in May 2026, is archived in
[`architecture-roadmap-2026-05.md`](architecture-roadmap-2026-05.md).

This page says what to work on next and how to tell when it is done. The order is a proposal by
the project manager. A change of a default or a release still needs the maintainer's decision.

## Where rustdl stands

The latest full run classified all 1,920 files of the ORE sample with the build that became 0.8.3
(`3451e2cc`), one thread per file, at the default budgets.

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
2. **142 files get no answer.** Nobody has sorted the current set by cause.
3. **The wedge can still miss things without knowing it.** Open cases are
   [#876](https://github.com/MaastrichtU-IDS/rustdl/issues/876) (a constraint that arrives late),
   [#883](https://github.com/MaastrichtU-IDS/rustdl/issues/883) (reflexive roles) and part of
   [#674](https://github.com/MaastrichtU-IDS/rustdl/issues/674) (role chains). The shapes reported
   in [#661](https://github.com/MaastrichtU-IDS/rustdl/issues/661) are fixed, but its cause remains:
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

- **Pull requests:** [#877](https://github.com/MaastrichtU-IDS/rustdl/pull/877), then
  [#880](https://github.com/MaastrichtU-IDS/rustdl/pull/880), then
  [#881](https://github.com/MaastrichtU-IDS/rustdl/pull/881). They fix
  most of the misses in #876. #877 first needs a fix for a subsumption it loses, and #880 for an
  empty class it loses. Four related shapes are still missed afterwards, also on `main`.
- **Known cost:** the three together make GALEN about 12% slower (median 8.7 s to 9.8 s). No
  single hot spot was found. Winning this back is follow-up work.
- **Also open:** [#883](https://github.com/MaastrichtU-IDS/rustdl/issues/883), empty classes missed
  when a role is reflexive through two inverse declarations.
- **Done when:** all three are reviewed and merged, every reproduction in #876 is a test, no
  answer is lost against `main`, and #883 is fixed.

### 1. Sort the 142 timeouts by cause

- **Why first:** it is cheap and it decides which speed work is worth doing. Earlier lists of slow
  files are out of date.
- **Work:** record the phase in which each file runs out of time (parsing, preparation,
  consistency, saturation, class tests, pair tests), its peak memory, and which other reasoners
  finish it.
- **Done when:** every file has one recorded cause, and the causes are ranked by number of files.

### 2. Prove "satisfiable" answers instead of trusting them

This addresses the 1,135 files without a guarantee. The starting point is the research branch
`codex/verified-finite-fallback`, which searches for small finite models and checks each one
against the original axioms. It is experimental, switched off and based on an older `main`. An
independent review found the checker sound, with two reporting defects to fix first; see the
[hand-off audit](https://github.com/MaastrichtU-IDS/rustdl/blob/docs/handoff-audit-2026-12-26/docs/handoff-audit-2026-12-26/README.md).
The four main test ontologies are still incomplete with it.

It should land as small pull requests, extracted from current `main`:

1. Bounded model search and the independent checker.
2. Regression fixtures and certificate validation.
3. Indexed checking.
4. Incremental and compact SAT encoding.
5. Reuse of checked models across classes and elements.
6. Witness-aware rules for inverse roles and inverse chains.
7. Scheduling, adaptive sizes and budgets.

Items 1 to 5 follow each other. Item 6 does not need them and can go in parallel, but it adds new
positive conclusions, so it needs its own soundness review. Item 7 is still research: the search
now relies on many short time limits, and these should become fixed amounts of work. The branch
also changes how saturation stores its results, even when switched off. That is a separate pull
request with its own full ORE run.

- **Limits:** some satisfiable classes have only infinite models, and some finite models are too
  large to find. This will reduce the 1,135, not remove it. The general argument for when a
  blocked graph gives a model is a separate task, in
  [blocking-obligations](assurance/blocking-obligations.md).
- **First pull request is done when:** the checker rejects deliberately broken models for every
  supported axiom type, refuses unsupported axioms, and changes nothing while switched off.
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
- Other speed work waits for the result of priority 1.

## What can run in parallel

| Work | Can start | Conflicts with |
|---|---|---|
| 0. Open pull requests | now | other changes to `hyper.rs` |
| 1. Timeout causes | now | other timing runs on the same machine |
| 2. Search and checker (items 1 and 2) | now | nothing: the code is new and separate |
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

## Keeping this page current

Update it after each release and whenever a priority finishes. Take the first table from a new
full ORE run, and check any "open" claim against current `main` before planning on it.
