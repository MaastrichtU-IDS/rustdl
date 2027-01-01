# Soundness net (#363): fixtures, oracle, known rows

The `soundness-net` CI job checks rustdl's answers on a fixed set of ontologies against a
stored oracle. It fails on:

- a false positive (FP);
- a miss that carries no signal (an unsignalled MISS);
- a signalled miss that `known.tsv` does not list (the ratchet);
- a known row that no longer occurs;
- a fixture that loses its completeness certificate (de-certification);
- a hang, a bad exit or a missing JSON key;
- a changed input.

**Green means nothing in this fixture set got worse. It is not a proof of FP=0.**

The job is fixture-driven and Linux-only. No reasoner runs at CI time except rustdl:
Konclude and HermiT ran once, when the fixtures were exported (`scripts/soundness-net/export.py`).

## Files

| file | what |
|---|---|
| `expected.jsonl` | one row per fixture: its input, its sha256, the stored oracle and its surfaces and queries |
| `cases/*.ofn` | generated and canary inputs (the law fixtures stay in place under `crates/owl-dl-cli/tests/fixtures/laws/`) |
| `real.tsv` | the real ontologies: pinned URLs and sha256 (fetched by `scripts/soundness-net/fetch_real.py`, not committed) |
| `known.tsv` | allowlisted rows: `#N` (an open issue) or `freeze` (a signalled miss present at the freeze) |
| `certified.txt` | fixtures whose `classify` reported `completeness_guaranteed` at the freeze |

## Tiers

| tier | fixtures | source | oracle |
|---|---|---|---|
| G | 450 | `scripts/gen` rounds 363c/d/n/u/z, 90 each (`select_sources.py`: every finding, then a round-robin over motif shape × polarity) | Konclude ∩ HermiT, both agreeing |
| C | 53 | the #708 canaries (37 that agree), the #705 canaries (`valid1`–`5`), and the 11 law fixtures | Konclude ∩ HermiT, both agreeing |
| A | 52 | the 48 gen cases where the peers disagree (363n; the adjudication is in `scripts/gen/README.md`), and the 4 #708 canaries below | HermiT, adopted after a hand proof |
| H | 101 | `scripts/gen` round 722s (profile `data_string`, #722 PR4): every `s_empty_inter` case, then a round-robin over motif shape × `ent`/`ctl` (see *Tier H*) | **HermiT alone** (`oracle_policy: hermit-only` on each row): Konclude has no `xsd:pattern` support. See *Tier H* below |
| R | 5 | pizza, ro, sio, family, wine (`real.tsv`) | per item: Konclude ∩ HermiT. An item they disagree on is `excluded`, so it is not scored |
| P | 8 | #692's fixture and the 7 #705 canaries that are outside OWL 2 DL | none: rustdl must finish, and report the input as out of profile (each row's `expect`) |

### Excluded on purpose

- **`oop_inv1t` (#708).** Konclude rejects it.
- **sulo.** It is Turtle, which the export's peer pipeline does not read.
- **go-basic, bibtex and the ORE pool.** They are too large for a CI job (hundreds of MB).
- **galen.** It is not in the pinned fetch (`scripts/fetch-real-ontologies.sh` has no source
  for it), and it costs minutes.
- **ro realize, and wine perpair and realize.** These are cost cuts: wine perpair exceeds 290 s
  with or without the #712 flag.

### Real ontologies: input notes

- **wine.** Konclude misreads the raw W3C RDF: it loses `AlsatianWine ⊑ Wine` and 239 more pairs
  HermiT has, and it omits two `food` classes. Both peers therefore read the ROBOT OFN
  conversion (`peer_input: ofn`). rustdl's closure is identical on the raw RDF and on the OFN
  (351 pairs, same hash), so this changes only the oracle, not the input under test. The two food
  classes the raw file merely references are listed in `unscored_classes`.
- **ro.** Konclude fails on the ROBOT OFN conversion ("hierarchy omits declared classes") but
  reads the raw `ro.owl`, so ro's peers read the raw bytes.
- **sio.** The pin is the 1.64 release, by commit of the `semanticscience` repo. Do not pin a
  `semanticscience.org/ontology/sio/v…` URL: they all redirect to the latest release, which is
  how the previous pin (1.62, fetched as v1.61) stopped resolving on 2026-12-23. The oracle
  was regenerated from the 1.64 bytes; its classes and closure (1,585 and 8,904) are those of
  1.62. `konclude-input/sio-classified.owx` must be regenerated from the pinned bytes.
- **family.** The Manchester server returns 503s, so a Wayback snapshot is the primary URL.

## Tier H: string facets, one oracle

Tier H holds generated string-facet cases (patterns, length facets, string enumerations and
their Booleans, under ∃, ∀, Range, counts, Functional and the ABox). **Their oracle is HermiT
alone**, and each row says so (`oracle_policy: hermit-only`, and in `provenance`):

- Konclude has no `xsd:pattern` support. Measured 2026-12-16, it reports nothing a pattern or
  length facet entails, so Konclude ∩ HermiT would score none of these cases, and a peer
  that reads a pattern as plain `xsd:string` can derive false entailments. Register entry
  K7 in [`docs/assurance/oracle-defects.md`](../../docs/assurance/oracle-defects.md).
- A single oracle can be wrong. The generator keeps to the subset where HermiT's reading
  (brics) is the XSD 1.1 language: literals and positive classes over `{a, b, c}`,
  `* + ? {m} {m,n}`, `|`, groups, and ASCII values. It never draws `.`, escapes, negated
  classes, the derived types or brics' operator characters (`scripts/gen/README.md`,
  *String-facet fuzz*). An FP on a tier-H row is adjudicated by hand against XSD 1.1 before it
  is trusted.
- **Selection.** From 300 cases (seed 20261216; 0 findings), in two batches, both with
  `select_sources.py`:
  - 36 by the G rule. The records carry no `polarity`, so that round-robin grouped by motif
    shape alone and did not balance entailed cases against their controls (#741 review).
  - 65 more, from `"polarity_from_motif": true` (the motif's `ent`/`ctl`) and
    `"include_shapes": ["s_empty_inter"]`. That takes all 43 `s_empty_inter` cases, so every
    count fold (`≥n`, `=n`, `≤n` over an empty intersection) and ∀/Range has an entailed fixture
    and a control, and two of each `ent`/`ctl` group of the other shapes (the length window
    included). The first 36 were kept, as they pin the U and P4 signals.
- **HermiT misreads `≤n` / `=n` over a `DataIntersectionOf`** (1.4.5, found in the #741
  review): it inverts the count. `≤1 p.(decimal[3,5] ∩ xsd:decimal)` with `1.5` and `9.5`
  reads inconsistent, and `≤1 p.(a+ ∩ b+)` (empty) with `"a"` and `"b"` reads inconsistent.
  The facet spelling, a `DatatypeDefinition` of the intersection, `≥n` and `∀` over a
  complement are read right. Every tier-H row whose fixture has an intersection (51, 16 with
  types) was re-adjudicated with each intersection rewritten as a `DatatypeDefinition`
  (exact in OWL 2), and none changed (the rewrite flips HermiT on four known-wrong controls).
  **Before adding tier-H rows, rewrite intersections the same way, or re-check them.**
  Records: `~/rustdl/sweeps/assurance/722/pr4/hrecheck/`, `i742/hermit-ctl*.out`. Register
  entry H1 in [`docs/assurance/oracle-defects.md`](../../docs/assurance/oracle-defects.md).
- **Scoring.** `check.py` judges the rows like any other, so an FP or an unsignalled miss FAILs.
  But one oracle cannot certify completeness: a hermit-only fixture is never frozen into
  `certified.txt`, and `check.py` refuses a `certified.txt` that names one.
- The rows were added with `export.py --append`, which leaves every other row byte-identical.

## Hand proofs (the four #708 canaries in tier A)

Each file asserts `Q(abx)`, so the KB is inconsistent iff `Q` is unsatisfiable. HermiT is right
in all four; Konclude disagrees.

- **par0_abx (inconsistent).** `Q(x) → R(x, a)`, and `a ∈ A` gives `a` an `R⁻`-predecessor
  `k ∈ K`. `InverseFunctional(R)` forces `k = x`, so `x ∈ Q ⊓ K`, which is disjoint.
- **cx1_abx (inconsistent).** `A ⊑ B`: `A ⊑ ∃W.(D1 ⊔ D2)`, and both `∃W.D1` and `∃W.D2` are
  subsumed by `B`.
  - For `g ∈ G`: `G ⊑ ∃U⁻.P` gives `p ∈ P` with `U(p, g)`, and `g ∈ B` (`G ⊑ B`).
  - `P ⊑ ∃U.A` gives `U(p, a)` with `a ∈ A ⊑ B`.
  - `P ⊑ ≤1 U.B` forces `a = g`, so `g ∈ A ⊓ G`, which is disjoint. So `G` is empty.
  - `B ⊑ ∃V.G` empties `B`, then `A` (`A ⊑ B`), `P` (`⊑ ∃U.A`) and `Q` (`⊑ ∃S.P`).
- **eb2_abx (inconsistent).** For `g ∈ G`, `G ⊑ ∃Z.P` gives `Z(g, p)` with `p ∈ P`.
  - `P ⊑ ∃U.A` gives `U(p, a)` with `a ∈ A`, and `A ⊑ ∃T⁻.P` gives `T(y, a)` with `y ∈ P`.
  - `U, T ⊑ Any` and `A ⊑ ≤1 Any⁻.P` force `y = p`. So `T(p, a)`, and `Domain(T) = P1` puts
    `p` in `P1`.
  - But `p` has the `Z`-predecessor `g`, against `P1 ⊑ ∀Z⁻.⊥`. So `G` is empty, and with it
    `A` (`⊑ ∃V.G`), `P` and `Q`.
- **eb2_ctl_abx (consistent; `P ⊑ P1` holds).** This is the same argument without `∀Z⁻.⊥`. Any
  `p ∈ P` has `U(p, a)`, `a`'s `T`-predecessor in `P` is `p` itself, and so `p ∈ Domain(T) = P1`.
  Konclude misses the pair.

## Tier P: out-of-profile inputs

The 7 other #705 canaries, and #692's fixture, restrict a non-simple role, which OWL 2 DL
forbids. HermiT refuses them, so there is no oracle. What #705 guarantees on them is still
checkable: every surface finishes, and it reports the input as out of profile. Each row's
`expect` names the fields: `nonsimple_out_of_profile` nonzero on `classify` and `consistent`,
and `completeness_guaranteed: false` on classify. A field that differs is an unsignalled miss;
a timeout is a hang. Only `r-ro perpair` has a limit of its own (`OWN_TIMEOUT`, 360 s): it asks the
tableau about every pair, needs 117 to 143 CPU-s alone, and does finish. On the pre-#705 head
(0fc52af4), #692's fixture hangs on both surfaces.

## Surfaces and the comparison

Each fixture lists the surfaces to run on it:

- `classify`, unbounded with `--pair-timeout-ms 0 --global-timeout-ms 0` (the other surfaces have
  no such flags and run at their defaults; a cut there is signalled);
- `perpair`: `classify` under `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`, which is checked for FPs only;
- `consistent`;
- `prophier`: `property-hierarchy --json`, run with `consistent` (#732). No oracle stores
  property subsumptions, so it is scored on `KB` alone: an oracle-inconsistent fixture must exit
  "ontology is inconsistent" or set `consistency_undetermined` (or another signal in its table),
  and an oracle-consistent one must not error;
- `realize`: types where the oracle has them (from the `N_x ≡ {x}` augmentation), else the KB
  verdict only;
- queries: `sat-expr --json` and `subclass-expr --json`. Exit code 3 is "no verdict", and counts
  as a signalled miss.

The comparison works on items:

- The items are `KB`, `unsat|C`, `te|C` (C ≡ ⊤), `pair|C|D` and `type|i|C`.
- When either side finds the KB inconsistent, only `KB` is compared.
- A pair implied by an unsatisfiable subject, or by a ⊤-equivalent target, is elided.
- `te|C` (`C ≡ ⊤`) is not scored on classify: `classify --json` has no `owl:Thing` node, so it
  could only be inferred from every class being under `C`. Export adds a
  `subclass-expr owl:Thing C` query for every such `C` instead.

Each surface has its own signal table, listed as `SIGNALS` in `check.py` and read with strict keys
(a missing key is an error). A miss is "signalled" only if a field in its surface's table is
raised.

The job then runs a second pass at default budgets (`--mode defaults`), which fails on FPs only,
since budget cuts make misses legitimate there. Tier P is checked in that pass too.

Both passes run in two CI jobs side by side. `soundness net` tests rustdl as shipped.
`soundness net (early answers off)` runs `check.py --early-answers off`, which sets
`RUSTDL_SHARED_MODEL=0`, `RUSTDL_SAT_INVERSE=0` and `RUSTDL_UNREAD_ROLES=0`. All are on by default since
the version after 0.9.0. The first two answer before the hypertableau and the main tableau are asked, and
the third keeps axioms from every engine, so a fault in the engines could stay hidden without this job. Each job proves which one it is: in the first, the JSON of `classify` must
have `saturation_inverse_cuts`, `shared_model` and `unread_existentials`, and that of `consistent` the first. No other command
may have them, and none in the second job. Anything else is an error. Both jobs use the same `known.tsv` and
`certified.txt`. If a `freeze` row stops occurring in only one of them, the files have to be split;
do not drop the row, because the other job still needs it.

Exit 3 with JSON (a signalled give-up) reads like exit 0 on every surface. An error exit saying
"ontology is inconsistent" reads as the answer KB on every surface, so a false inconsistency
there is an FP, not a missing answer.

## known.tsv and the freeze

- **`#N` rows** name an open issue. A `MISS` or `FP` row covers that outcome. A `HANG` row
  covers a timeout only; a crash under a `HANG` row still fails. An `#N` row that no longer
  occurs **warns**, so the issue can be closed and the row dropped.
- **`freeze` rows** are the signalled misses present when the fixtures were frozen. Such a row
  stays OK while the miss stays signalled. It **fails** if the miss loses its signal, or once
  the miss stops occurring (remove the row, which tightens the ratchet). A `freeze` row can never
  cover an FP.
- **The freeze itself.**
  `check.py --write-known --bin <main build> --real-dir <fetch dir>` rewrites `known.tsv` and
  `certified.txt` from one full run, both or neither. It refuses an FP, an unsignalled miss or a
  non-hang error that has no `#N` row. A lost certificate is accepted: re-freezing is the
  decision to accept it, and the PR diff of `certified.txt` shows it.

Current `#N` rows: none.

Until #712's fix, `r-ro` needed three `#712` `HANG` rows (`perpair` and 2 queries): the per-query
tableau ran to its deadline on ro since d4808527 (`RUSTDL_TABLEAU_PARENT_EQ_BLOCK`). With the fix
all three finish, and the rows were removed.

Before #708 (e7311344), `c708-cx1_abx` needed three `#661` rows: rustdl reported it consistent,
with `relies_on_trusted_consistency`, against the hand proof above. #708 fixed it and 19 other
#708 canaries' KB verdicts, and the freeze was retaken on e7311344.

#664, #667, #669 and #693 have no `#N` rows. Their InverseFunctional shapes occur in 198 G
fixtures, and on main none of those gives an FP or an unsignalled miss. A signalled miss in those
shapes is a `freeze` row like any other.

## Updating

- **A rustdl change that fixes a miss.** The net fails on the stale `freeze` row, or warns on a
  stale `#N` row. Remove the row.
- **A change that loses a certificate or adds a signalled miss.** If it is accepted, re-freeze
  with `--write-known` and review the diff of `known.tsv` / `certified.txt` in the PR.
- **New fixtures.** Edit `select-config.json` (kept off-repo with the oracle caches), run
  `select_sources.py`, then `export.py`, which needs Konclude, HermiT and ROBOT. Then re-freeze.
- **An upstream change to a real ontology.** `fetch_real.py` fails on the sha. Re-pin it in
  `real.tsv` and in `scripts/fetch-real-ontologies.sh`, re-export, and regenerate its
  `konclude-input/*-classified.owx`.

## Calibration (2026-12-12)

Every check here was run once, with the result shown. A net that cannot fail proves nothing.

- **The checker.** `check.py --self-test` gives 63 checks: one scenario per outcome row, the
  defaults-mode pass, the `known.tsv` round trip, and `main()`'s refusals (an unknown `--only`
  id, `--write-known` on a subset, an orphan known row, an empty fixture set).
  `scripts/soundness-net/sabotage.py` loosens each of 39 rules in a copy of `check.py`, and the
  self-test catches every one. Run it after changing the checker.
- **Pre-#708 head (a8a7bc40) against this freeze.** It fails with 59 signalled misses on the
  #708 canaries. Current main passes.
- **Pre-#705 head (0fc52af4).** Tier P fails it with 16 FAILs:
  - **2 are the #692 hang**, on classify and on consistent.
  - **14 are the missing out-of-profile signal.** This binary predates that key, and the
    calibration wrapper filled the key with 0.

  The other tiers pass on that head, because #705 changed nothing on valid input.
- **Stored mutants, each against its own base.** A mutant's catches are the failures its control
  (same base) does not have.
  - **MU1** (`∃u.C` folds to ⊤): 148 FPs on the 90 shipped 363u fixtures, where its control is
    green. On every other fixture it adds nothing, because the mutation only fires on
    universal-role input.
  - **MD1** (`data_case_split_risk` always false): outside its own round it adds 10 unsignalled
    misses, on 363z data-split fixtures. Rebased (#758) and re-run at 08cbe209 against a control
    at the same base, it adds no new miss: it removes the signal on 7 facts, on 4 g363d
    fixtures, that the control already misses.
  - **The full kill matrix** for the stored mutants is in `scripts/mutants/registry.tsv`
    (#363 part 2a).

## Determinism and budgets

Every classify call is unbounded, and a fixture was kept only if its verdict holds under load.

- **Repeat runs.** Two full runs on e7311344 gave identical verdicts except for one signal,
  `consistency_undetermined` on an ro query, which comes from a wall-clock cut. The answer and
  its other signals were the same.
- **Contention.** A run under 5× CPU contention (five workers on one core, on a8a7bc40) gave the
  same verdicts, except that wine classify gained `derived_same_undecided`, also a wall-clock
  signal. The answer was the same.
- **Why that cannot flip the gate.** No `freeze` row depends on those signals: none of the 120
  carries a timing-dependent signal.
- **Cost.** A full pass costs about 700 CPU-s (the three #712 HANG rows each wait out the 120 s
  call timeout), and the defaults pass about 550 CPU-s.

The fixture set is checked against itself: `check.py --self-test` replays scripted answers
through a fake binary, one scenario per outcome row, and must give exactly the named outcome for
each. It runs first in CI.
