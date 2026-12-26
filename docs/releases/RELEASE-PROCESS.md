# Release process

> **Setting this up on another machine?** `owl-reasoner-harness/docs/SETUP-ON-A-NEW-MACHINE.md`
> covers provisioning, which nothing here does: the ORE corpus source (Zenodo DOI
> 10.5281/zenodo.18578, `ore2015_sample.zip`, md5 `109f04cf8f124eb551d33c100e549730`, unzipping to
> **1,920** `.owl` files), peer-reasoner acquisition and its `Binaries/Konclude` trap, the pin-and-
> verify two-arm procedure, and what each metric means with its attached trap. Until 2026-08-26 that
> information existed only in an uncommitted file on one host.

Every gate here exists because omitting it shipped, or nearly shipped, a wrong number.
Cross-references name the incident.

## 1. Gates, in the order they should run

| gate | command | catches | cost |
|---|---|---|---|
| unit + lint | `cargo test --workspace --exclude owl-dl-py`, `cargo clippy … -D warnings`, `cargo fmt --all -- --check` | ordinary regressions | minutes |
| **FP=0 net** | `./scripts/run-soundness-diff.sh` | false subsumptions on curated fixtures | ~4 min |
| **corpus report + verdict gate** | `owl-reasoner-harness/scripts/release-corpus-report.sh <version> <binary> <prev-baseline.json>` | **answer changes**, wall/RSS drift | ~20 min |
| **two-arm full sweep** | harness `run` over all 1,920, previous release vs candidate | `ok → dnf` regressions | ~4 h/arm |
| **MISSED net** (when trading completeness) | `missed-net.sh sweep/net` | ΔMISSED vs Konclude ∪ HermiT | ~10 min/arm |
| **per-pair FP gate** | `cargo test -p owl-dl-reasoner --test per_pair_fp_gate -- --ignored` | false positives on `subclass`/`is_subclass_of`, which the FP=0 net **cannot see** | seconds |
| **deep-nesting matrix** (#699) | `cargo test --release -p owl-dl-reasoner -p owl-dl-cli --test deep_nesting --test deep_nesting_cli -- --ignored` | a stack overflow at the default nesting limit (30,000) in a command or library entry point that CI checks only under a lowered limit | ~7 min wall at `-j10` (3 build, 4 run), ~14 CPU-min |

`owl-dl-py` is excluded from tests only because pyo3 cannot link libpython in this
environment — a pre-existing environment issue, not a skip.

### The FP=0 net does not cover the per-pair query surface

`konclude_closure_diff.rs` diffs **`classify`** closures. #76 — a real false
positive — lived on the `subclass`/`explain`/`is_subclass_of` path, which
`classify` never consults while `trust_sat` is on, so the net was *structurally
blind* to it and it shipped for months on `pizza`, a fixture the net checks every
run and reported `FP=0 MISSED=0 VERIFIED` for throughout.

`per_pair_fp_gate.rs` closes that. It runs the same oracle diff under
`RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`, which withdraws the wedge `Sat`-trust so
refuted pairs reach the tableau the per-pair surface uses.

**Demonstrated, not argued.** Under the same sabotage (`RUSTDL_MAX_TRIAL_MERGE=0`,
reverting #76): the classify-only net reports `pizza 499=499 FP=0 VERIFIED`, while
the per-pair gate reports `501 vs 499, FP=2` and fails. Re-run that sabotage after
touching either flag — a gate that cannot be made to fail is not a gate.

## 1a. Yanking, and why it needs no token

**crates.io's web UI yanks.** Log in, open the crate, use the per-version controls. This
matters because the publishing setup deliberately keeps **no** crates.io credential
anywhere — the API token was revoked and releases go through trusted publishing (OIDC) —
so `cargo yank`, which does need a token, would mean minting one back just to retire a
dead version. The UI sidesteps that entirely. Verified 2026-09-04 on `owl-dl-cli`.

If you ever do need the CLI form, mint a token scoped **`yank` only** and crate-scoped to
the single crate, then revoke it. A `yank`-scoped token cannot publish, which is a
different risk class from the publish token. Note crate scopes are validated as
*patterns*, not against existing crates — a mismatch there is what produced the 403 during
the 0.4.25 release.

**Yank ALL versions, not just the newest.** Retiring only the top version makes
`cargo install <crate>` resolve the next one down, i.e. something *older* — strictly worse
than doing nothing. Check reverse dependencies first (`/api/v1/crates/<crate>/reverse_dependencies`);
at 0 nothing anywhere resolves the crate and the yank breaks no build. Yanks are
reversible (`cargo yank --undo`).

**Confirm the outcome by running the command, not by reading the registry.** Post-yank,
`cargo install owl-dl-cli` fails with
`error: could not find owl-dl-cli in registry crates-io with version *` (exit 101), and
`cargo add rustdl` still resolves — the library path is unaffected. Those two checks are
what distinguish "retired" from "broke the registry for consumers".

## 2. The three gates are not substitutes for each other

This is the most expensive lesson in the list, and it was learned twice.

* **CI green does not imply FP=0.** The `closure-diff soundness net` CI job is
  `workflow_dispatch`-only and its fixtures are never provisioned. Green CI means fmt +
  clippy + unit tests.
* **The MISSED net cannot see an `ok → dnf`.** Its frame is drawn from *completers*, so
  it structurally cannot observe an ontology falling off the cap. A flip needs the full
  sweep too.
* **Neither the sweep nor the MISSED net can see a VERDICT change.** On 2026-08-15,
  `--pair-timeout-ms 5` passed both pre-registered clauses (`ok → dnf` = 0, ΔMISSED
  +0.78%) while flipping `ore_ont_16372` from `consistent=false` to `consistent=true`
  on an ontology Konclude, HermiT and rustdl's own `consistent` all call inconsistent.
  Both arms *completed*, so it was not `ok → dnf`; and `aligned_closures` excludes
  unsatisfiable classes on both sides, so an all-unsat ontology contributes ~nothing to
  ΔMISSED. That is what the corpus report's verdict gate is for.
  See `docs/2026-08-15-pair5-default-blocked.md`.

**The pre-registered rule for any change trading completeness for speed is now three
clauses:**

> Ship iff `ok → dnf` = 0 **AND** ΔMISSED < 5% **AND** no ontology changes its
> `consistent` verdict.

## 3. The corpus report

`owl-reasoner-harness/scripts/release-corpus-report.sh` runs a fixed population and
emits a markdown block for the release notes plus a baseline JSON for the next release
to diff against. It exits non-zero if a verdict flipped or an ontology was lost.

**The population is 400 stratified + 24 sentinels** (`baselines/release-population.txt`).
The sentinels are not decoration: `ore_ont_16372` — the ontology behind the verdict gate
— is **not** in the stratified 400, so that population is blind to the defect that
motivated the gate. A stratified sample is drawn to be *representative*; these cases
matter precisely because they are not. The sentinel list is every ontology that has
exposed a real defect here (the verdict flip, the `unsat_probe` cluster, the `saturate`
bucket, `10019`, the DKey discriminators `9347`/`5368`, the O(k²) print loop `10125`,
the RSS tail `11085`, and the four that went `ok → dnf` in v0.4.8).

**Add a sentinel whenever an ontology exposes a defect.** That is the maintenance rule.

### Re-baseline on the machine you are gating on

The `lost_ontologies` clause asks whether an ontology finished **inside the cap**, which
the machine decides as much as the binary. Against a v0.4.23 baseline measured on faster
hardware, a good v0.4.24 build reported **2 lost, FAIL**; re-measuring the *same v0.4.23
binary* on the candidate's own host moved the **median 0.21 s → 0.53 s across all 424**,
and host-matched the gate PASSed with 0 lost — the candidate in fact classified one more.
A reasoner change cannot slow a median 2.5×; that inversion is the tell.

`release-corpus-report.py` records `host` (`node`/`system`/`machine`/`cpu_count`) and
prints a **⚠️ CROSS-HOST** or **⚠️ NO host** warning into the markdown block when the
baseline cannot be compared to the current run. It warns rather than fails: a cross-host
baseline does not make the run wrong, it makes *that one clause* uninterpretable.
`verdict_flips` is machine-independent and stays trustworthy either way. The baselines
through v0.4.27 are hostless and will always warn.

Re-baselining costs one run (~6 min for 424). **Do not swap baselines to turn a FAIL into
a PASS** — that is legitimate only after showing independently that the arms are
indistinguishable on the disputed ontologies.

### A reported loss is a candidate, not a finding

The sweep runs at `jobs 8`, and contention manufactures `ok → dnf`. Adjudicate every
reported loss **sequentially, on an idle host, alternating arm order, 3 runs each**,
comparing wall *and* the content triple (rows, unsat, equivalence groups).

The script's own confirmation pass re-runs losses at 3× the cap and may relabel itself
"CAP-BORDERLINE, gate PASSES". **Do not accept that as the adjudication.** At v0.4.28 it
measured `ore_ont_2574`/`ore_ont_7192` at 61.3 s and 62.2 s against a 60 s cap and called
them borderline; run sequentially on an idle host they take **21–34 s — half the cap** —
with content identical across all 12 runs. The confirmation pass was itself contended, so
its numbers were 2–3× the idle wall. Same conclusion, but reached from evidence rather
than from a label the instrument gave itself.

**Pick the comparison binary by `binary_sha`, not by filename.** The pin that produced the
v0.4.27 baseline is named `rustdl-v0.4.27-cand` and self-reports `0.4.26`, having been
built before the bump. Match the `binary_sha` recorded in the baseline JSON.

### v0.4.18 baseline

424 ontologies, 60 s cap, 1 thread, binary `17aeec66e978`:

| | classified | DNF | empty output |
|---|---|---|---|
| count | **414** | 10 | 0 |

| | mean | median | p90 | max |
|---|---|---|---|---|
| wall (s) | 3.95 | 0.21 | 7.33 | 59.84 |
| peak RSS (MiB) | 151.7 | 19.5 | 356.7 | 6711.6 |

13 reported inconsistent · 27 flagged incomplete.

## 4. Comparison rules that have each cost a wrong result

* **Compare CLOSURES, not reductions.** `direct_subsumptions` is a transitive
  *reduction*: losing one subsumption promotes an endpoint to a direct edge, so a diff
  of `direct` rows shows *additions* where the closure only shrank. That produced three
  false soundness alarms in one sitting (2026-08-15).
* **Strip `#` banner lines before diffing output.** They carry per-phase wall timings
  and differ between any two runs. Including them reported **1,322 unexplained
  differences** where the truth was 1,702 identical + 50 permitted + **0** (2026-08-14).
* **Verify the instrument can see the thing.** A first pass compared the harness's
  `out_sha256` and reported "0 differences" — that field is `None` for every case in
  both arms, because the wrapper redirects stdout. It was comparing `None != None`
  while 50 ontologies had genuinely changed output, one by 978,892 rows (2026-08-14).
* **A broken instrument must not read as a result.** The corpus report's first
  invocation said "0 classified, 424 DNF" — a plausible catastrophic regression that
  was a bad `--only` format. `skipped` rows now abort with the harness's own reason.
* **Judge peer outcome from CONTENT, not exit code** — and point the check at the right
  stream. Konclude exits 0 on junk input and writes an ~896-byte `Thing`/`Nothing`
  hierarchy; it also prints its *log* to stdout and the taxonomy to `-o`. Reading the
  log once made a successful 55 ms classification look like a refusal (2026-08-14).
* **Normalise both sides before calling anything an FP.** Expand `EquivalentClasses`
  into pairwise subsumptions and exclude thing-equivalent and unsatisfiable classes
  symmetrically. A raw `SubClassOf` diff has produced a spurious FP figure **three**
  times, most recently 3,577 pairs that were zero after normalisation.
* **Pin binaries per configuration and verify the pin discriminates.** Name the path
  after the configuration, immediately after the build, and check it against an input
  whose answer differs between arms. A shared build path has twice measured the wrong
  configuration, once wasting a two-hour scan.

## 5. Cutting the release

1. Run the gates above; the corpus report must exit 0 — **against a baseline measured
   on this host** (§3). If it exits 1 on `lost_ontologies`, adjudicate sequentially
   before treating it as a regression; a contended sweep manufactures losses.
2. Bump `Cargo.toml`. **After** the plugin jar is on the GitHub release, bump `version` and
   `download` in `protege/update.properties` in a second PR: Protégé offers updates from that
   file on `main`, and the workflow cannot push there. Forgotten from 0.8.0 to 0.8.2.
3. **Re-measure the `wine` freshness canary and update `CLAUDE.md` if it moved.** At
   v0.4.18 it went ~74 s → **~38 s** unbounded and ~4.6 s → **~2.7 s** at
   `--pair-timeout-ms 25`. Without the update the next reader sees 38 s and diagnoses a
   stale binary — a failure already on record.
4. Write `docs/releases/v<version>.md`. **Lead with any output-visible change**, not
   the performance numbers: v0.4.18 removed `direct` rows for unsatisfiable subjects
   (pizza 314 → 188 rows), which matters more to a downstream parser than any speedup.
5. Paste the corpus report block into the notes.
6. Commit, tag `v<version>`, push both. Tag a commit on `main` (normally the release PR's
   squash-merge commit). Every release workflow starts with `ci-gate` (#756): it waits up to
   120 min for `soundness net` and Linux and Windows `build & test` on the tagged commit,
   and refuses to build or publish if any is red, cancelled or never appears. So a commit
   with no CI run (a `[skip ci]` commit, or a branch commit that was never a PR head or a
   main push) cannot be released, and a failed nightly or manual CI run on the tagged
   commit blocks until it is re-run green. A `workflow_dispatch` dry run is gated the same
   way on the head of the selected ref.
