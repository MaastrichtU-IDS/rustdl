# Real-ontology corpus

The bench harness ships with synthetic EL chains (`bench synthetic-el`)
and 87 small differential fixtures (`crates/owl-dl-bench/fixtures/`).
Neither captures how rustdl behaves on *real* ontologies of the shape
the project targets — EL-heavy biomedical TBoxes plus a few SROIQ-heavy
upper ontologies that drive the gaps in
[`outperform-hermit-plan.md`](outperform-hermit-plan.md).

The "real corpus" is a small, fixed set of public ontologies fetched
on demand by [`scripts/fetch-real-ontologies.sh`](../scripts/fetch-real-ontologies.sh).
The script downloads each source, then converts it to OWL functional
syntax (`.ofn`) using ROBOT inside the `obolibrary/robot` Docker image,
because both `owl-dl-bench` and the `rustdl` CLI only parse `.ofn`
(see [crates/owl-dl-bench/src/main.rs](../crates/owl-dl-bench/src/main.rs)
and [crates/owl-dl-cli/src/main.rs](../crates/owl-dl-cli/src/main.rs)).

Files land in `ontologies/real/` which is gitignored (see
[`.gitignore`](../.gitignore)), so the corpus is reproducible from
upstream rather than vendored.

## Inventory

| Slug | Source URL | Format | Why we want it |
|---|---|---|---|
| `sio` | `https://semanticscience.org/ontology/sio.owl` | RDF/XML | Named in the baseline gap table; SROIQ-heavy with role chains (`hasParticipant ∘ inverse(hasFeature) ⊑ …`). Currently does not finish in 90 s on the tableau side — the canonical test for the saturation-inverse-chain work in [`outperform-hermit-plan.md`](outperform-hermit-plan.md). |
| `sulo` | `https://w3id.org/sulo/sulo.ttl` | Turtle | Lightweight Smart Upper Ontology; useful as a small SROIQ shape that's well outside the EL fragment. Pairs with SIO as a sanity check that the tableau path is exercised. |
| `family` | `https://www.cs.man.ac.uk/~stevensr/ontology/family.rdf.owl` | RDF/XML | Robert Stevens' family ontology. Length-3 role chains (`hasParent ∘ hasParent ∘ …`) and inverse-functional + symmetric roles — the canonical "coverage gap" workload from [`outperform-hermit-plan.md`](outperform-hermit-plan.md) (rustdl currently rejects / times out where HermiT reports inconsistent in 8 s). |
| `pizza` | `https://raw.githubusercontent.com/owlcs/pizza-ontology/dc48fca9142ab9ba63fb2cfb8732c1129278ffdf/pizza.owl` (v2.0, co-ode IRIs; formerly `http://protege.stanford.edu/ontologies/pizza/pizza.owl`; regenerate `konclude-input/pizza-classified.owx` with `scripts/konclude-oracle.sh` after refetching) | RDF/XML | Canonical SROIQ tutorial ontology (disjointness, covering axioms, value restrictions). Small enough to classify quickly; verdicts are well-known from HermiT/ELK, so divergences are immediately suspicious. |
| `ro` | `http://purl.obolibrary.org/obo/ro.owl` | RDF/XML | The OBO Relations Ontology — pure object-property axiomatization. Exercises role hierarchy, property characteristics, and the `SubObjectPropertyOf` chain rules with no class-level complexity. |
| `go-basic` | `http://purl.obolibrary.org/obo/go/go-basic.obo` | OBO | Gene Ontology, "basic" cut. ~50k classes of canonical EL — `partOf` / `isA` heavy. Stress test for the saturation engine's scaling. |
| `ore-10908-sroiq` | ORE 2015 sample (`ore_ont_10908.owl` from `ontologies/external/ore2015_sample.zip`) | RDF/XML | Phase 0 soundness-net broadening: full SROIQ with complex role chains (R), qualified cardinality (Q), inverses, and nominals — the same fragment as SIO that produced all 38 recorded `trust_sat` false positives; 693 classes, HermiT-classified reference produced (1 738 axioms). |
| `ore-15516-alchoiq` | ORE 2015 sample (`ore_ont_15516.owl` from `ontologies/external/ore2015_sample.zip`) | RDF/XML | Phase 0 soundness-net broadening: ALCHOIQ(D) with qualified cardinality, inverses, role hierarchy, and nominals in 85 classes; **HermiT reports inconsistent** — .ofn fixture left on disk for future use (no current test references it). |
| `ore-15672-shoin` | ORE 2015 sample (`ore_ont_15672.owl` from `ontologies/external/ore2015_sample.zip`) | RDF/XML | Phase 0 soundness-net broadening: SHOIN with unqualified cardinality (N), inverses, role hierarchy, and nominals in 83 classes — covers the N-flavour number restriction clash semantics not present in the Q-carrying picks; HermiT-classified reference produced (324 axioms). |
| `wine` | W3C OWL-guide `wine` + `food` (`http://www.w3.org/TR/2003/PR-owl-guide-20031209/{wine,food}`), merged | RDF/XML | The canonical SHOIN(D) tutorial ontology — **nominal-heavy** (207 `ObjectHasValue`/`ObjectOneOf` value restrictions on regions/grapes/colors) + 39 `DisjointClasses` + 88 equivalences in 137 classes. The corpus's stressor for **nominal / value-restriction reasoning**, a class of entailment no other fixture exercised. wine imports food which circularly imports wine; `fetch_wine` strips both `owl:imports` and merges locally. **FP=0, MISSED 57 → 34 → 31 → 29 → 9 → 8 → 2 → 0 (full Konclude parity, 653=653).** 57→34: nominal lever (region/color cluster via NomKey fold + transitive-ABox propagation, `docs/nominal-lever-scoping-2026-06-06.md`). 34→31: precise `≤n`-cardinality clash deps unblock wedge backjumping (v0.3.5, `docs/backjump-reconcile-2026-06-06.md`). 31→29: defined-SUB sweep (`food#Fruit`, `docs/classify-recovery-scope-2026-06-07.md`). 29→9: MaxKey lever (defined-class `≤n`-cardinality conjunct, appellation⊑varietal `Beaujolais ⊑ Gamay`, +20 cascade). 9→2: ForallKey lever (defined-class `∀R.OneOf` conjunct; seeds: told-`∀` + functional+`∃`nominal→`∀`), sugar `⊑WhiteNonSweetWine`. 2→0: ForallKey ≤1-driven variant (per-class `≤1 R` + `∃R.{a}`→`∀R.OneOf`, R need not be globally functional), closing the Sancerre/SemillonOrSauvignonBlanc chain. **Residual 0 — full Konclude parity** (FP=0 AND MISSED=0). The nominal-completeness project is complete; see `docs/wine-residual-31-diagnosis-2026-06-07.md` for the four levers (defined-SUB sweep, MaxKey, ForallKey ×2 paths + ≤1-driven). See `docs/corpus-wine-2026-06-06.md`. |

| `bibtex` | ORE-2015 sample (`ore_ont_3341.owl` = `edu.mit.visus.bibtex`) | RDF/XML | **Datatype-heavy** real fixture: 41 `DataMinCardinality` + 40 `DataPropertyDomain` + 39 `DataPropertyRange`, 15 classes, 16-pair closure. Validates Phase-D on real data — `fetch_bibtex` extracts + converts from `ore2015_sample.zip`. **FP=0, MISSED=0** (full HermiT parity). Meta-finding: real datatypes don't drive *non-redundant* classification (hierarchies are told), so this is the real-data soundness guard while the synthetic `tests/fixtures/datatype/` suite remains the D4/D5 completeness test. See `docs/corpus-datatype-2026-06-06.md`. |

## Ground-truth (reference classification)

The closure-diff harness compares against a HermiT-inferred reference at
`ontologies/real/konclude-input/<slug>-classified.owx`, produced by
[`docker/robot/classify-oracle.sh`](../docker/robot/classify-oracle.sh):

```sh
docker/robot/classify-oracle.sh ontologies/real/wine.ofn \
    ontologies/real/konclude-input/wine-classified.owx
```

Both `ontologies/real/` and the references are gitignored; regenerate from
upstream with the fetch script + the oracle above. The closure-diff tests
(`crates/owl-dl-reasoner/tests/konclude_closure_diff.rs`, all `#[ignore]`d) SKIP
when a fixture is absent.

## Refresh

```sh
./scripts/fetch-real-ontologies.sh
```

Pin a different ROBOT image with `ROBOT_IMAGE=obolibrary/robot:v1.9.5`
(or any tag from <https://hub.docker.com/r/obolibrary/robot/tags>).
The default is `obolibrary/robot:v1.9.6`, matching
[`docker/robot/oracle.sh`](../docker/robot/oracle.sh) so the
classification harness and the differential oracle agree on tooling.

The script is idempotent: re-running it overwrites both the source and
the converted OFN, picking up any upstream updates. Downloads go
through whatever `HTTP(S)_PROXY` is set in the environment, which on
the lab's machines points at `proxy.unimaas.nl:3128`.

## Recover alehif-test and notgalen

These two required closure tests use the [ORE 2015 sample](https://doi.org/10.5281/zenodo.18578).
The archive stores Functional Syntax under an `.owl` extension. Copying
the bytes directly preserves the original axiom order.

| Fixture | Member under `pool_sample/files/` | Declared classes | Expected closure pairs |
|---|---|---:|---:|
| alehif-test | ore_ont_3640.owl | 167 | 247 |
| notgalen | ore_ont_1016.owl | 3,087 | 32,739 |

Run from the repository root with Python 3.9+ and Java on PATH (tested
with JDK 21). Use a new download directory or pass existing files directly.

```sh
cache=$(mktemp -d)
curl -fL https://zenodo.org/records/18578/files/ore2015_sample.zip -o "$cache/ore2015_sample.zip"
curl -fL https://github.com/ontodev/robot/releases/download/v1.9.11/robot.jar -o "$cache/robot.jar"
python3 scripts/restore-ore-fixtures.py "$cache/ore2015_sample.zip" "$cache/robot.jar"
./scripts/run-soundness-diff.sh
```

The first argument also accepts an extracted `pool_sample/files` directory.
The script checks SHA-256 pins for both members and the standalone jar,
then uses ROBOT 1.9.11 with bundled HermiT and the same subclass and
equivalence generators as `docker/robot/classify-oracle.sh`. The legacy
test names mention Konclude. These regenerated references use HermiT
and reproduce the historical closure counts. Check the two `[fp0]` lines
for the counts above and zero FP, MISSED, unsat_FP and unsat_MISSED.

Each pair is written to gitignored `ontologies/external/` as
`NAME.ofn` and `NAME-classified.owx`. Pass `--replace` to regenerate
both pairs, or `--output DIR` to compare against existing references
without overwriting them. Both classifications finish before installation.
The full gate also requires the other corpus fixtures.

## Caveat: data-property stripping

> **Caveat — data property handling has changed (Phase D1, 2026-06-02):**
> Earlier versions of rustdl hard-rejected ontologies declaring
> data properties, hence the existence of stripped variants
> (family-stripped.ofn, ro-stripped.ofn, sio-stripped.ofn) that
> remove every data-related axiom. Phase D1 (commit `e34aeb6`)
> changed this to a silent drop: ontologies parse, data axioms
> are silently dropped, and the result is a sound
> under-approximation of the full classification. Phases D4 and
> D5 add a preprocessing pass that derives class axioms from
> specific data-axiom patterns (Functional+DataMin, DataMin>Max,
> DataPropertyDomain inference, SubDataPropertyOf transitivity,
> intersection-equivalence propagation, integer-range facet
> intersection). The test `data_axiom_declarations_silently_dropped`
> pins this behavior. Stripped variants remain useful for
> benchmarking the object-property fragment in isolation; the
> originals can now be classified.

## Using the corpus from a bench run

```sh
# Single ontology — uses the orchestrator's default settings.
./target/release/owl-dl-bench classify ontologies/real/sio.ofn

# Full corpus — same flags as the synthetic / 87-fixture runs.
./target/release/owl-dl-bench corpus ontologies/real --repeats 5

# Through the public CLI with the baseline timeout flag.
./target/release/rustdl classify --pair-timeout-ms 200 ontologies/real/sio.ofn
```

`owl-dl-bench corpus DIR` walks `DIR` for `.ofn` files; mixing real and
synthetic-converted ontologies in the same directory is intentional.

## What's *not* here

- **SULO from `w3id.org/sulo/`** is the file the baseline doc refers to
  as "SULO classify"; the original 466 ms baseline number predates
  this corpus pin, so refresh runs are not strictly apples-to-apples
  against that table until SULO's release date is captured here too.
- **ORE 2015 Live** — the strategy v2 plan reserves
  `xtask fetch-ore-2015` for this. That task is still
  `not implemented yet` in [xtask/src/main.rs](../xtask/src/main.rs);
  the real corpus here is the on-ramp until that lands.
