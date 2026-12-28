# rustdl

Sound, performant **OWL 2 DL (SROIQ) reasoner** in Rust, with Python bindings.
No JVM, no subprocess — native classification via [PyO3](https://pyo3.rs).

`rustdl` beats HermiT on every measured ORE workload and wins outright against
Konclude on Horn-fragment ontologies. See the
[project README](https://github.com/MaastrichtU-IDS/rustdl) for the full
benchmark table.

## Install

```sh
pip install rustdl
```

Wheels are published for CPython 3.10+ on Linux (x86_64, aarch64), macOS
(Apple Silicon), and Windows (AMD64). Other platforms build from the sdist
(needs a Rust toolchain).

## Quick start

> Prefer a guided walkthrough? See
> [**Debugging an ontology with rustdl**](https://github.com/MaastrichtU-IDS/rustdl/blob/main/docs/python-ontology-qa.md)
> — an end-to-end QA tutorial (classify → `debug()` → justify/repair → fix → read
> inferred facts).

```python
import rustdl

# A small OWL 2 DL ontology ships inside the wheel (gzip-compressed) — no
# download needed. `examples.pizza()` returns its file path (decompressed
# into a per-user cache dir on first use); `examples.PIZZA_NS` is its
# namespace, so class IRIs are PIZZA_NS + local name (e.g. + "Pizza").
from rustdl.examples import pizza, PIZZA_NS, SULO_NS

# Classify. Format is auto-detected from the extension:
# .ofn (OWL Functional), .owx (OWL/XML), .rdf / .owl (RDF/XML), .omn (Manchester).
result = rustdl.classify(pizza())

print(f"{len(result.classes)} classes, {len(result.unsatisfiable)} unsatisfiable, "
      f"complete={result.complete}")
# -> 88 classes, 0 unsatisfiable, complete=True

# Query the computed hierarchy
print(result.is_subclass(PIZZA_NS + "BoxedPizza", PIZZA_NS + "Pizza"))
# -> True
print(len(result.subclasses_of(PIZZA_NS + "FoodMaterial")))
# -> 25

# The pizza ontology is aligned to the SULO upper ontology, so reasoning
# spans both — e.g. a pizza-making timestamp is inferred to be a SULO StartTime:
print(result.is_subclass(PIZZA_NS + "BakingStartTime", SULO_NS + "StartTime"))
# -> True

# Other hierarchy queries (all take full class IRIs):
result.superclasses_of(PIZZA_NS + "Cheese")        # -> list[str]
result.equivalent_classes(PIZZA_NS + "Pizza")      # -> list[str]
result.direct_subsumers(PIZZA_NS + "BoxedPizza")   # -> list[str] (Hasse-direct parents)
```

### Bundled examples

Three real ontologies ship inside the wheel, gzip-compressed (~200 KB total).
They classify with **no network access** — each `examples.X()` decompresses
its ontology into a per-user cache dir (`$XDG_CACHE_HOME/rustdl/examples` or
`~/.cache/rustdl/examples`) on first use, then reuses it. Each `examples.X_NS`
is the namespace, so a class IRI is the namespace plus the local name.

| helper | ontology | classes | notes |
|---|---|---|---|
| `pizza()` / `PIZZA_NS` | ontostart pizza | 88 | SULO-aligned pizza-making ontology; classifies instantly + complete |
| `sulo()` / `SULO_NS` | SULO (Simple Upper-Level Ontology) | 17 | tiny; classifies in milliseconds |
| `sio()` / `SIO_NS` | SIO (Semanticscience Integrated Ontology) | ~1600 | realistic larger workload; takes tens of seconds. Class IRIs are numeric codes, e.g. `SIO_NS + "SIO_000006"` ("process") |

```python
import rustdl
from rustdl import examples

r = rustdl.classify(examples.sulo())
print(r.is_subclass(examples.SULO_NS + "StartTime", examples.SULO_NS + "Object"))
# -> True
```

## API

### Classification

```python
result = rustdl.classify(path, *, per_pair_timeout_ms=1000, saturation_only=False)
result = rustdl.classify_bytes(data, format="ofn", *, per_pair_timeout_ms=1000, saturation_only=False)
```

- `per_pair_timeout_ms` — bound each subsumption test (**default 1000**;
  `0` = unbounded). A pair that exceeds the budget is recorded as "not
  subsumed": **sound** (never a false subsumption) but the result may be
  **incomplete**. When that happens, an `IncompleteClassificationWarning`
  is emitted and `result.complete` is `False`. (The same warning also fires
  when `result.wedge_hierarchy_blind` is `True`; see the table below.) Pass `0` for the complete,
  unbounded classification. The default bounds pathological SROIQ inputs
  so classification can't hang silently. Conversely, on nominal-heavy
  ontologies (e.g. the W3C wine ontology) the engines never terminate on
  the hard pairs and only burn the full budget, so a *low* value like
  `per_pair_timeout_ms=25` is much faster with no completeness loss
  (wine: 7.5× faster, identical hierarchy, MISSED=0 vs HermiT).
- `saturation_only` — skip the tableau entirely; EL-closure-only
  under-approximation. Dramatically faster on mostly-EL ontologies, and
  always `complete` (no tableau ⇒ nothing is cut).

`classify` / `classify_bytes` return a `Classification`:

| member | type | meaning |
|---|---|---|
| `.classes` | `list[str]` | all declared class IRIs |
| `.unsatisfiable` | `list[str]` | classes proved `⊑ ⊥` |
| `.inconsistent` | `bool` | whole ontology unsatisfiable |
| `.complete` | `bool` | `False` if any pair hit the timeout (result may miss edges) |
| `.timed_out_pairs` | `int` | how many pairs hit the timeout |
| `.prep_timed_out` | `bool` | `True` if the global budget ran out during preparation, so only a partial saturation closure is reported (implies `.complete is False`) |
| `.conversion_timed_out` | `bool` | `True` if, with `RUSTDL_HARD_GLOBAL_DEADLINE=1`, the budget ran out during conversion, so only part of the ontology was read (implies `.prep_timed_out`) |
| `.consistency_undetermined` | `bool` | `True` if the inconsistency pre-check reached no verdict (or classify's consistency probe gave up, #446), so `.inconsistent is False` means "no clash found", not "proven consistent" |
| `.wedge_hierarchy_blind` | `bool` | `True` if role-hierarchy matching was off (Layer A), so sub-role / inverse / symmetric entailments may be missing even with `.complete` |
| `.wedge_abox_blind` | `bool` | `True` if classify trusted wedge models that touch a nominal while some `ABox` fact did not apply in them: not given to the classify wedge, or given for an individual the model lacks (#533), so entailments that depend on an individual's facts may be missing even with `.complete` |
| `.tbox_individuals_unseeded` | `bool` | `True` if classify's probes did not instantiate some individual named in a `TBox` nominal that has no `ABox` fact (`RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` off, the default; #608), so entailments that follow from what the `TBox` says about it may be missing even with `.complete` |
| `.is_subclass(sub, sup)` | `bool` | is `sub ⊑ sup` entailed? |
| `.subclasses_of(cls)` | `list[str]` | every `D` with `D ⊑ cls` |
| `.superclasses_of(cls)` | `list[str]` | every `D` with `cls ⊑ D` |
| `.equivalent_classes(cls)` | `list[str]` | classes equivalent to `cls` |
| `.direct_subsumers(cls)` | `list[str]` | Hasse-direct parents of `cls` |

### One-shot queries

Each parses the file, answers one question, and returns:

```python
rustdl.is_consistent(path)                        # -> bool
rustdl.is_class_satisfiable(path, class_iri)      # -> bool
rustdl.is_subclass_of(path, sub_iri, sup_iri)     # -> bool
rustdl.is_instance_of(path, class_iri, indiv_iri) # -> bool
rustdl.instances_of(path, class_iri)              # -> list[str]
rustdl.realize(path)                              # -> dict[str, list[str]]
```

`realize` returns each individual IRI mapped to its most-specific entailed
class IRIs.

`is_consistent`, `is_class_satisfiable` and `is_subclass_of` emit
`TrustedConsistencyWarning` when the answer rests on the KB being consistent and
the only evidence is the consistency wedge's model, which is not proven complete
(#392, #401). Nothing was cut, so it is not an `IncompleteQueryWarning`.

`diagnose` and `debug` emit `CompletenessNotGuaranteedWarning` (#752) when the
ontology is consistent and the list of unsatisfiable classes is not guaranteed
complete: every class returned is unsatisfiable, but one not returned may be too.
That is every consistent ontology outside the fragment where
`Classification.completeness_guaranteed` is `True` (pure EL, nothing cut, dropped
or trusted).

The per-query functions emit it too (#674) when the call's answer rested on a
main-tableau model the reasoner did not prove (a pair block where role chains were
not encoded, #712; `rustdl.unencoded_chain_block_sats()` counts them process-wide).
A "satisfiable", "not entailed", missing instance or "consistent" may then be a miss.

`is_class_satisfiable`, `is_subclass_of` (#428), `is_instance_of`,
`instances_of`, `same_individuals`, `different_individuals`,
the `class_expression_*` queries, `object_property_values`,
`data_property_values`, the property disjointness queries and the
`materialize_inferred_*` property functions raise `RustdlError` on a KB they find
inconsistent, and emit `ConsistencyUndeterminedWarning` when a positive answer's
KB consistency could not be determined (#369). On an ontology with no individual,
only an answer the main tableau found is checked (a bounded main-tableau check,
#457); a told, saturation or query-wedge answer is not, so on an inconsistent
TBox-only KB it is returned with no error or warning (see
`docs/known-limitations/tbox-only-inconsistency-light-route.md`). `is_class_satisfiable(path, owl:Thing)` is the consistency check
itself (#427): it returns `False` on an inconsistent KB rather than raising.

> For repeated queries over the same ontology, prefer `classify(path)` once and
> query the returned `Classification` — each top-level function re-parses.

### Inference materialization

```python
rustdl.materialize_inferred_subclass_axioms(path)   # -> list[tuple[str, str]]
rustdl.materialize_inferred_class_assertions(path)  # -> list[tuple[str, str]]
```

`materialize_inferred_subclass_axioms` yields `(sub, sup)` pairs for every
entailed subsumption (excluding reflexive, `owl:Thing`/`owl:Nothing`, and
unsatisfiable classes). `materialize_inferred_class_assertions` yields a
`(class, individual)` pair for each individual's most-specific entailed types,
as `realize` reports them. Useful for writing an inferred ontology back to
disk. Both warn when their answer may be short, as `classify` and `realize` do:
`IncompleteClassificationWarning` for the subclass pairs, `IncompleteQueryWarning`
and `DirectTypesUnverifiedWarning` for the class assertions.

### Errors

```python
rustdl.RustdlError            # base — catches everything from the library
rustdl.ParseError             # the OWL file couldn't be parsed
rustdl.UnsupportedAxiomError  # HasKey, role chains > length 2, etc.
rustdl.UnknownClassError      # an IRI argument isn't a declared class
```

```python
try:
    result = rustdl.classify("ontology.ofn")
except rustdl.ParseError as e:
    print(f"bad input: {e}")
except rustdl.RustdlError as e:
    print(f"reasoning failed: {e}")
```

## Soundness & coverage

`rustdl` is **sound**: every reported subsumption is a genuine entailment
(FP=0 against Konclude on the validation corpus). Completeness is partial — the
default classifier is empirically near-complete across the measured corpus but
not provably complete on all of SROIQ. `saturation_only` and
`per_pair_timeout_ms` are sound-but-incomplete by construction.

Axioms the conversion cannot represent (data-property and datatype axioms outside
the recognized preprocessing patterns, `HasKey`, SWRL rules with a
built-in atom or a data variable that more than one atom uses, and `Import`
declarations, which are never resolved) are dropped rather
than raising an error: reasoning proceeds over the rest, a sound
under-approximation. Every query then emits `DroppedAxiomsWarning` (#597), and
`dropped_axioms(path)` reports their kinds and counts. An axiom kept in a weaker form
is counted too, under an `approximated (…)` kind: every axiom using `xsd:date`, which is
outside the OWL 2 datatype map and has no disjointness from other datatypes (#759). Other
SWRL rules are applied as DL-safe rules, over the named individuals. Role
chains longer than 2 are supported (decomposed into length-2 chains).

See the [project documentation](https://github.com/MaastrichtU-IDS/rustdl) for
the full coverage matrix, soundness contract, and architecture notes.

## License

Apache-2.0 OR MIT.
