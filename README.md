# rustdl

[![CI](https://github.com/MaastrichtU-IDS/rustdl/actions/workflows/ci.yml/badge.svg)](https://github.com/MaastrichtU-IDS/rustdl/actions/workflows/ci.yml)
[![version](https://img.shields.io/github/v/tag/MaastrichtU-IDS/rustdl?sort=semver&label=version&color=blue)](https://github.com/MaastrichtU-IDS/rustdl/tags)
[![license](https://img.shields.io/badge/license-Apache--2.0%20OR%20MIT-blue)](#licensing)
[![Rust](https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust&logoColor=white)](https://www.rust-lang.org)
[![Python](https://img.shields.io/badge/Python-3.10%2B-blue?logo=python&logoColor=white)](https://pypi.org/project/rustdl/)
[![Protégé plugin](https://img.shields.io/badge/Prot%C3%A9g%C3%A9-plugin-blue)](protege/README.md)

A **sound** OWL 2 DL (SROIQ) reasoner in Rust. Konclude-style hybrid: a
consequence-based **saturation** engine handles the EL-ish fragment, a
**tableau** + hypertableau **wedge** handles the rest of SROIQ, and an
orchestrator picks per query. Parsing and the OWL model come from
[`horned-owl`](https://github.com/phillord/horned-owl).

## Status

A working classifier, consistency checker, and instance reasoner for SROIQ(D)
with first-class data properties.

- **Sound.** Every reported subsumption is a genuine entailment.
- **Consistent.** Consistency via a consequence-based ABox-saturation pre-check
  plus the tableau.
- **Completeness.** On the EL/Horn fragment with no timeout the hierarchy is
  complete by construction; beyond it the classifier trusts the wedge's `Sat`
  verdicts unless a check finds that their model is wrong — empirically
  near-complete on the measured corpus, not *provably* complete.
- **Proofs.** A step-level, rule-by-rule proof tree for any entailment — a
  checkable certificate of soundness on the EL/Horn fragment.
- **Explain.** A responsible-axiom set for any entailment (minimal guaranteed on the
  EL/Horn fragment, and said so when it is not), narrowable to the responsible fragment.
- **Repair.** Root-cause diagnosis of unsatisfiability plus minimal, verified
  fixes.
- **Report.** A self-contained HTML report bundling the explanations, diagnosis,
  and repairs.

## Coverage

**Supported (sound; complete on the EL/Horn fragment where the guarantee holds — see completeness note):**

- SROIQ object-property reasoning — role hierarchies; transitive, symmetric,
  asymmetric, irreflexive, functional, inverse-functional; inverse roles; role
  chains (longer chains decomposed to 2-leg cascades).
- Class expressions — intersection, union, complement, nominals (`{a}`),
  existential / universal restrictions, qualified cardinality (`≥n R.C`, `≤n R.C`).
- `DisjointClasses`, `EquivalentClasses`, `DisjointUnion`.
- ABox — `ClassAssertion`, `ObjectPropertyAssertion`,
  `NegativeObjectPropertyAssertion`, `SameIndividual`, `DifferentIndividuals`;
  consistency via an ABox-saturation pre-check + clash-pattern checks.
- **Data properties are first-class** (default-on) — data-property axioms lower to
  the object fragment; concrete domains cover integer / float / decimal / dateTime /
  dateTimeStamp / string value-membership, faceted ranges, `DataOneOf`, flat
  `DataUnionOf` / `DataIntersectionOf` / `DataComplementOf`, and bounded data
  cardinality. `xsd:date`, outside the OWL 2 datatype map, is kept only in part, and every
  axiom using it is reported in `dropped`.
  [`docs/datatype-coverage.md`](docs/datatype-coverage.md) lists what each datatype gets.

**Inferred queries beyond classification** (reasoner API + CLI `--json` + Python):
object/data **property hierarchy**, **property values**, **same / different
individuals**, **disjointness**, and complex (anonymous **Manchester**)
**class-expression** satisfiability / entailment / instances — all sound, each
reporting an `incomplete` flag.

**SWRL rules** are read and applied by every command as DL-safe rules; see
[SWRL rules](#swrl-rules) for what is supported.

**Sound under-approximation (dropped *and reported*, never an error):** any axiom
the conversion can't represent — the narrow datatype tail (nested composite
ranges like `DataComplementOf(DataUnionOf(…))`, `∀` / range / cardinality *over* a
union or complement, unparseable / cross-datatype literals), plus `HasKey`, SWRL
rules with a built-in atom or a data variable that more than one atom uses,
unresolved `Import`s (rustdl never loads an imported ontology: merge the
import closure first, e.g. `robot merge`, and remove the `Import` declarations),
and other unsupported constructs. Reasoning proceeds over the supported
fragment; the dropped axioms are surfaced as a count-by-kind diagnostic
(`dropped_axioms`, a `dropped` block in `--json`, a stderr warning). Positives
depending on them may be missed, never falsely asserted. String datatypes
(`xsd:pattern`, length facets, the derived string types) have their own page:
[`docs/string-datatypes.md`](docs/string-datatypes.md) says what is exact, what is
weakened or dropped, and which signal reports it.

## SWRL rules

rustdl reads SWRL rules in every input format and applies them in every command. There is
nothing to switch on. For example, with this ontology:

```
ObjectPropertyAssertion(:hasParent :Anna :Bram)
ObjectPropertyAssertion(:hasBrother :Bram :Carl)
ClassAssertion(:Doctor :Carl)
SubClassOf(ObjectSomeValuesFrom(:hasUncle :Doctor) :HasDoctorUncle)

# hasParent(x, y) and hasBrother(y, z) -> hasUncle(x, z)
DLSafeRule(
  Body(ObjectPropertyAtom(:hasParent Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#y>))
       ObjectPropertyAtom(:hasBrother Variable(<urn:swrl:var#y>) Variable(<urn:swrl:var#z>)))
  Head(ObjectPropertyAtom(:hasUncle Variable(<urn:swrl:var#x>) Variable(<urn:swrl:var#z>))))
```

`rustdl realize` reports that Anna is a `HasDoctorUncle`, and `rustdl property-values` lists that
Carl is her uncle. To ask which axioms and rules make it so (with full IRIs):

```sh
rustdl justify family.ofn property <Anna> <hasUncle> <Carl>
```

**Rules apply to named individuals only.** This is the usual "DL-safe" reading. If the ontology
only says that Anna has *some* parent, without naming one, the rule above doesn't apply to that
parent.

| Rule atom | Supported |
|---|---|
| class, including class expressions | yes |
| object property | yes |
| `sameAs`, `differentFrom` | yes |
| data property | yes, unless several atoms share the same data variable |
| built-in, such as `swrlb:add` or `swrlb:greaterThan` | no |

- **Skipped rules are reported.** A rule with an unsupported atom is skipped as a whole and
  counted in `dropped`, with the reason. rustdl may then miss answers, but it doesn't give wrong
  ones because of it.
- **Large rules.** A rule is also skipped if it would become more than 100,000 axioms.
  `RUSTDL_RULE_GROUNDING_MAX` changes that limit.
- **Speed.** rustdl first looks for a model without the rules and checks the rules on it. It only
  does the full work if a rule fails there or is in doubt. `RUSTDL_RULES_LAST=0` turns this step
  off. Ontologies with many individuals or nominals can still take much longer than without rules.
- **Long chains.** A rule that extends its own property, such as `r(x, y), r(y, z) -> r(x, z)`,
  is slow on long chains. With 300 individuals in a row, `consistent` gives no verdict.
- **Lists of property assertions.** `property-values` also lists the object property assertions
  that rules derive. It proves each one, and tries at most 10,000 assertions in at most a minute
  for the rules, so it says that some may be missing. It doesn't look for data values that rules
  derive. `realize --properties` lists neither, and says so. `justify` answers for a single
  assertion.

[The design](docs/superpowers/specs/2026-12-27-swrl-rules-design.md) has the exact semantics and
the reasons behind them.

## Crates

`owl-dl-core` (IR + normalization), `owl-dl-saturation` (EL closure),
`owl-dl-tableau` (SROIQ tableau + hypertableau wedge), `owl-dl-datatypes`
(concrete domains), `owl-dl-reasoner` (orchestrator + public API), `owl-dl-verify`
(diagnostic-only: an independent finite-model check of the EL closure, pure-EL
only, not wired into any reasoning path), `owl-dl-cli` (`rustdl` binary),
`owl-dl-bench` (corpus/benchmark harness), `owl-dl-py` (Python bindings).
`xtask` holds build automation.

## Quickstart

### Python

```sh
pip install rustdl          # Python 3.10+, prebuilt ABI3 wheels
```

```python
import rustdl

# classify — input format (OFN / OWX / RDF-XML / Manchester .omn) is auto-detected.
# Bounded by default: per_pair_timeout_ms=100, global_timeout_ms=60000 (ms).
result = rustdl.classify("ontology.ofn")
print(f"{len(result.classes)} classes, {len(result.unsatisfiable)} unsatisfiable")
result.complete                                                # False if a timeout cut any pair
result.is_subclass("http://ex.org/Sub", "http://ex.org/Sup")   # -> bool
result.direct_subsumers("http://ex.org/Sub")                   # -> list[str]

# Tune the budgets (ms) — each cut pair defaults to "not subsumed" (sound); 0 disables a bound:
rustdl.classify("ontology.ofn", per_pair_timeout_ms=25, global_timeout_ms=30000)
rustdl.classify("ontology.ofn", per_pair_timeout_ms=0, global_timeout_ms=0)   # no time limit (in Python the sweep keeps 200 ms per probe)

rustdl.is_consistent("ontology.ofn")   # -> bool
rustdl.debug("ontology.ofn")           # consistency + root/derived unsat + justifications + repairs

# justify one entailment, or many against the same ontology (prepare once, reuse):
rustdl.justify("ontology.ofn", ["unsat", "http://ex.org/Bad"])   # -> list[str] (Manchester)
onto = rustdl.prepare("ontology.ofn")            # parse + per-ontology justification state
onto.justify(["subclass", sub, sup])             # same result, without re-deriving it
onto.justify_all(["unsat", cls], max=10)         # up to `max` justifications (`justify_all_result` says which are minimal)
```

`prepare` pays the per-ontology setup once — use it whenever you justify more than
one entailment of the same ontology (the returned object is single-threaded: use it
from the thread that created it).

More surface — inferred property assertions, subproperty axioms, existential
successors, `justify`/`repair` — in the end-to-end
[QA tutorial](docs/python-ontology-qa.md).

### Rust

```sh
cargo add rustdl   # in-process library — no JVM, no subprocess
```

> The `rustdl` crate is an umbrella that re-exports `owl-dl-reasoner`'s API *and* the
> exact `horned-owl` it is built against, so one dependency suffices. Depending on
> `owl-dl-reasoner` directly also works, but then pin `horned-owl@1.4` explicitly: it
> requires `^1.4`, while a bare `cargo add horned-owl` resolves the latest major
> (3.x), which Cargo installs *alongside* 1.4 — and the `SetOntology<RcStr>` built
> with 3.x is a different type from the one `classify` accepts, so the example below
> fails with a type mismatch.

```rust
use rustdl::classify;
use rustdl::horned_owl::io::ParserConfiguration;
use rustdl::horned_owl::io::ofn::reader::read as read_ofn;
use rustdl::horned_owl::model::RcStr;
use rustdl::horned_owl::ontology::set::SetOntology;

let src = std::fs::read_to_string("ontology.ofn")?;
let (onto, _): (SetOntology<RcStr>, _) =
    read_ofn(&mut std::io::Cursor::new(src), ParserConfiguration::default())?;

let h = classify(&onto)?;                          // full class hierarchy
println!("{} classes", h.classes().len());
h.is_subclass("http://ex.org/Sub", "http://ex.org/Sup");   // -> bool
for parent in h.direct_subsumers("http://ex.org/Sub") {
    println!("{parent}");
}
```

Bounded variants (`classify_with_budget`, `classify_with_timeout`) and
consistency / instance queries live in the same crate; see
`cargo run -p owl-dl-reasoner --example embed_classify`. For the command-line
tool instead, see [CLI](#cli).

#### Incremental EL classification (experimental Rust API)

This opt-in API is unstable. Callers should handle future update outcomes
and rebuild reasons.

For an in-memory sequence of edits, start with the resolved ontology above
and supply each batch as a `SetOntology<RcStr>`. Keep the reasoner settings
fixed for the life of the session.

```rust
use rustdl::session::{ElSession, Update};

let mut session = ElSession::new(onto)?;
let (delta, _): (SetOntology<RcStr>, _) = read_ofn(
    &mut std::io::Cursor::new("Ontology(SubClassOf(<urn:A> <urn:B>))"),
    ParserConfiguration::default(),
)?;
let base = session.revision();
match session.add(&delta)? {
    Update::Local { subjects, axioms } => println!("{subjects} rows from {axioms} axioms"),
    Update::Fresh(reason) => println!("Rebuilt because of {reason:?}"),
    _ => println!("Revision committed"),
}
let hierarchy = session.classification();
assert!(hierarchy.is_subclass("urn:A", "urn:B"));
let patch = session.taxonomy(Some(base));
assert_eq!(patch.base_revision, Some(base));
if let Some(r) = session.last_receipt() {
    println!("{} reused, {} reclassified, {} changed", r.reused, r.reclassified, r.changed);
}
```

The initial revision is 1. Each successful transaction, including a no-op,
advances it once. Errors preserve the previous revision, receipt and patch.
Revision numbers are local to a session. Start with `taxonomy(None)` and
request a new full snapshot after reconnecting. The session keeps only the
last transition. Passing any base other than its immediate predecessor
returns a full snapshot with `base_revision == None`.

For a full snapshot, discard the previous taxonomy. For a patch, check the
base revision, remove the `retired` IRIs and replace each supplied row in
full. Rows use IRIs and contain all named superclasses including self.
Unsatisfiable classes have empty rows and implicitly entail every live
class. Always replace the unsatisfiable set and status flags, even for an
empty patch. Recompute derived views such as direct parents and equivalence
groups from the updated relation. An incomplete result can omit true edges.
The borrowed response must be consumed or copied before the next edit.

The receipt counts reused and reclassified live subjects separately from
changed rows. A redundant edit can require classification yet change no
answers. A fresh rebuild has zero reuse and compares both classifications
by IRI to produce its patch. Elapsed time includes the update and any
snapshot comparison, excluding parsing and response construction.

Milestone 2 converts just the addition batch when the base uses the
class language below, optionally with named role inclusions,
binary role chains and transitivity over ordinary named roles. It checks
types across the full session and classifies the affected module as before.
Bases with domain, range, data restrictions, inverse or symmetric role
axioms still require full conversion on every update, even when only a
local module is reclassified. No numeric converter IDs are shared across
revisions.

On GO-basic, the [single-core review benchmark](https://github.com/MaastrichtU-IDS/rustdl/pull/797#issuecomment-7914486135)
measured about 3.1 CPU seconds per fresh classification and 1.77 seconds
per update with milestone 1's full conversion. With batch conversion,
the same host took about **2.1 ms of wall time per update**. These
measurements cover small additions. Larger affected modules cost more.

To compare both conversion paths on the same 50 edits, set
`RUSTDL_SESSION_OFN` to an absolute path to a clean EL functional-syntax
ontology and run the following commands. The first checks each result
against fresh classification. The second reports median update wall time,
excluding parsing, initial classification and the fresh comparison.

```sh
cargo test --release -p owl-dl-reasoner --lib corpus_differential -- --ignored --nocapture
cargo test --release -p owl-dl-reasoner --lib corpus_conversion_comparison -- --ignored --nocapture
```

For clean pure EL inputs the session can reuse rows outside affected
bottom-locality modules. A term declaration, label and subclass axiom can
arrive together. Subclass and equivalence edits can use intersections and
existential restrictions on named roles. Only disjointness between named
classes is eligible for local updates. For example,
`DisjointClasses(ObjectSomeValuesFrom(:r :A) :B)` returns
`Fresh(Fragment)`. New names and individual declarations can join the
session. Assertions that leave pure EL trigger a fresh run.

`session.apply(&additions, &removals)` removes exact annotated components
before adding the batch. For a new release, `session.replace(next)?` takes
ownership of the complete resolved snapshot and computes the changes.
Both paths retain the new metadata and check entity types. Snapshot
comparison skips matching individual annotation assertions by identity.
It still scans them for type conflicts.

On a base eligible for batch conversion, the session can retract
`SubClassOf` and `EquivalentClasses` axioms in the supported class
language, including intersections and existential restrictions. It also
handles `DisjointClasses` between named classes. Each deleted occurrence
must have at least one trigger and none may be global. The session checks
every alternative trigger against the old signatures. For a conjunction,
all its symbols must be present in the same signature. The session
then extracts the affected modules from the revised ontology. Rows can
lose entailments, equivalence groups can split, and empty classes can
become satisfiable. Removing the last declaration and logical use of a
class retires its row. Query by IRI because row positions may change.

On the same bases, additions and removals of named role inclusions,
binary role chains and transitivity can stay local. For `r ⊑ t` and
transitivity of `r`, the session checks for `r` in each old signature.
For `r ∘ s ⊑ t`, both roles must occur in that signature. The session
recomputes affected modules after applying the entire batch, so a new
class axiom can activate a previously unused chain.

Role edits on bases requiring full conversion still rebuild. So do
changes to domains, ranges, inverse roles, longer chains, inclusions
involving the top or bottom role, and removal of a role declaration.
The existing half-ontology module limit applies to role edits too.
Other unsupported logical removals still rebuild.

The session remembers entity types conservatively until it compacts its
locality index. Compaction retains the classified rows and regenerates
the index and signatures from the committed revision. It runs when
the combined symbol and type map entry count has grown by more than
25% or 256 entries, whichever is larger, since the last index build.
It also runs after more logical or class declaration removals than
the larger of 4,096 and the current rule count. These limits control
retained history. They do not cap live ontology size or process memory.
If the new index exceeds its limits the next edit rebuilds.
Other rebuild reasons include a change of entity type or fragment,
conversion gaps, global edits and modules larger than half the logical axioms. The index also declines
reuse above 16 million retained signature entries or nesting depth 128.
Use the returned hierarchy's completeness and consistency signals even
after a rebuild. A failed edit leaves the previous answers available.

To compare explicit edits and snapshot replacement in both directions,
set `RUSTDL_SESSION_OFN` and `RUSTDL_SESSION_NEXT` to two absolute
functional-syntax paths. The mixed test uses only the first input.

```sh
cargo test --release -p owl-dl-reasoner --lib corpus_snapshots -- --ignored --nocapture
cargo test --release -p owl-dl-reasoner --lib corpus_mixed -- --ignored --nocapture
cargo test --release -p owl-dl-reasoner --lib corpus_class_removals -- --ignored --nocapture
cargo test --release -p owl-dl-reasoner --lib long_index_sequences -- --ignored --nocapture
```

## Build & test

```sh
cargo build --workspace --release     # Rust 1.88+, edition 2024
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
```

## RDF/XML input

When two OWL expressions share an RDF collection, the parser can consume
the list on its first use. On a partial read, the CLI, Python bindings and
benchmark runner retry with separate list cells, preserving the members and
their order. The retry handles blank nodes with one `rdf:first` and one
`rdf:rest` per cell, optionally typed `rdf:List`. It redirects matching
axiom annotations to the copy and skips malformed or cyclic lists individually.
The copy budget is the larger of 1,024 cells and four times the original
triple count. A list that no longer fits is left out, and shorter ones can still
follow. Shared `owl:withRestrictions` lists are outside this repair because the
parser also consumes the facet nodes.

The retry can also supply missing annotation declarations for plain or
language-tagged strings on declared schema entities or the ontology. It checks
the whole graph. For example, a predicate used in a restriction or on a
declared individual is ineligible, as are reserved RDF, RDFS, OWL and XSD terms.

It also reads definitions in the OWL 1 style (`:P owl:unionOf ( :A :B )`, and
`intersectionOf`, `oneOf`, `complementOf`) and `:P owl:equivalentClass …` of a name that is
an `rdfs:Class` or has no type, as if it were an `owl:Class`. If the file also uses the name
as a datatype or a property (or, if nothing types it as a class, as an individual), or if an
operand does not fit, they stay unmapped (#775). A place in `owl:hasKey` or `owl:onProperties`
does not count as use as a property: OWL 2 allows a name to be a class and a property.

A file that ends before its root element does is an error, as is one without a root element.

If the parser reports unmapped content, rustdl reasons over the axioms it could read.
Check `dropped` for `RDF/XML: unmapped triples` and, separately, `RDF/XML:
unmapped structures` (such as disconnected expressions already assembled
by the parser). These counts withhold `completeness_guaranteed` even if
reasoning finished within budget. The CLI warns on stderr and Python emits
`DroppedAxiomsWarning`. Check declarations and imported vocabulary before
relying on a missing entailment. Syntax errors can still prevent loading.

Even after an apparently complete read, rustdl checks ontology annotations
for logical predicates (#853). For a named ontology it can recover named
subclass and disjointness axioms, individual equality and inequality, and
assertions of declared object and data properties with matching values.
Ambiguous cases, including anonymous headers without a recoverable subject,
appear under `RDF/XML: unresolved logical ontology annotations` and prevent
a completeness guarantee. This check sees only what reaches the ontology.
A logical triple discarded from an RDF list cell can still escape detection.

## CLI

Prebuilt binaries for Linux (x86-64/aarch64, musl-static), macOS (aarch64) and
Windows (x86-64) are attached to every
[release](https://github.com/MaastrichtU-IDS/rustdl/releases/latest) — that is the
supported way to get `rustdl`.

> **`cargo install owl-dl-cli` no longer works, on purpose.** All five versions
> `0.1.0`–`0.3.0` were **yanked on 2026-09-04**, so the command now fails with
> `error: could not find owl-dl-cli in registry crates-io with version *` instead of
> silently installing the `0.3.0` from 2026-06-05 — a binary predating every soundness
> and completeness fix since June. The crate is deliberately unpublished going forward
> (it depends on a `[patch.crates-io]` fork of `horned-owl`, so a crates.io build would
> not compile), and it was frozen at `0.3.0` while the project reached `0.4.26`.
>
> A loud failure is the point: the warning that used to live here only reached people who
> read it, and `cargo install owl-dl-cli` is precisely what someone types instead.
> **All five had to go, not just `0.3.0`** — yanking only the newest would have made
> `cargo install` fall back to `0.2.2`, which is older. Yanks are reversible
> (`cargo yank --undo`) and nothing depended on the crate (0 reverse dependencies).
>
> Get the CLI from the [release binaries](https://github.com/MaastrichtU-IDS/rustdl/releases/latest).
> The six published crates — the five libraries plus `rustdl` — ARE current.

To build from source instead:

```sh
cargo install --git https://github.com/MaastrichtU-IDS/rustdl owl-dl-cli   # builds the `rustdl` binary

rustdl classify  ontology.ofn               # full class hierarchy (default)
rustdl classify  ontology.ofn --pair-timeout-ms 25 --global-timeout-ms 60000  # bounded run
rustdl consistent ontology.ofn
rustdl subclass  ontology.ofn <sub> <sup>
rustdl instances ontology.ofn <class>
rustdl realize   ontology.ofn [--properties] # per-individual types (+ inferred object & data property assertions)

# inferred queries (each also available as `--json` and in the Python API):
rustdl disjoint          ontology.ofn                  # disjoint classes + disjoint object/data properties
rustdl individuals       ontology.ofn                  # inferred same / different individuals
rustdl property-hierarchy ontology.ofn                 # inferred object/data property hierarchy
rustdl property-values   ontology.ofn                  # inferred object/data property values
rustdl sat-expr          ontology.ofn '<CE>'           # satisfiability of a Manchester class expression
rustdl subclass-expr     ontology.ofn '<sub>' '<sup>'  # is SubClassOf(ce1, ce2) entailed
rustdl instances-expr    ontology.ofn '<CE>'           # instances of a Manchester class expression

rustdl justify   ontology.ofn <query…>      # a responsible-axiom set (why it holds), minimal where guaranteed
rustdl justify --laconic ontology.ofn <query…>  # pinpoint the responsible PART of each axiom
rustdl repair    ontology.ofn <query…>      # minimal axiom removals to break an entailment
rustdl prove     ontology.ofn <sub> <sup>   # step-level DL proof tree
rustdl diagnose  ontology.ofn               # root vs derived unsatisfiable classes (where to start fixing)
rustdl report    ontology.ofn -o report.html # self-contained HTML debugging report
rustdl explain   ontology.ofn <sub> <sup>   # which engine answered (saturation vs tableau)
rustdl finite-model ontology.ofn [C [D]] --max-size N --timeout-ms MS [--json] [--model] [--write-certificate OUT]
rustdl finite-model ontology.ofn [C [D]] --check-certificate IN [--json] [--model]
rustdl verify-el ontology.ofn [--json]      # diagnostic: build a finite model from the EL closure and
                                             # check the axioms it handles against it, via code
                                             # independent of the saturator
```

[`finite-model`](docs/finite-model.md) searches for a checked witness of consistency,
class satisfiability, or a counterexample to subsumption. Only a checked model proves a result.

**`verify-el`** is a diagnostic, not a reasoning path — it is not wired into `classify`,
`consistent`, or `realize`. It only runs on ontologies in the pure-EL fragment (exits **3**,
`Unresolved`, on anything else). Its independence is of CODE, not of input: the model it checks
against is *built from* the saturator's own closure, and only 13 of the 25 `Axiom` variants have
a check at all — everything else contributes an `Unresolved` row rather than a verdict. It exits
**0** (`Verified`) when the model built from rustdl's own EL saturation closure satisfies every
axiom it can check. A **2** (`Violated`) means the model built from the reported closure fails an
axiom — a strong lead, not a proof: the model builder is itself an under-approximation in places,
and every known imprecision found so far points toward a **spurious** violation, never toward a
false all-clear (three reproduced cases in
`docs/known-limitations/verify-two-expansion-paths-split-a-witness.md`). Exit **3**
(`Unresolved`) covers several distinct routes, not just one: the model builder itself refusing
outright (a bound tripped, or a construct outside the checker's covered fragment), a check-time
axiom/concept shape the evaluator does not yet handle, content axioms silently dropped at
conversion (before this checker ever saw them), or a `Verified` check result downgraded because
of either of the last two — never treated as a clean `Verified`. **1** is an I/O/parse error.

**Bounded classification** — sound under-approximation (every reported subsumption
still holds; pairs not decided in time default to "not subsumed", never a false
one):

- `--pair-timeout-ms N` — cap each pairwise tableau probe (default 5; `0` =
  no time limit per pair; node caps and trusted wedge `Sat` answers can still leave the result
  incomplete). Good for pathological SROIQ where a few pairs never terminate.
- `--global-timeout-ms N` — a budget for the whole classify (`0` = unbounded),
  counted from the start of parsing: each probe is cut at the smaller of the
  per-pair and global budgets, so total probing can't grow with the pair count.
  By default parsing and conversion always finish, and once they have used the
  budget up, saturation and preparation run unbounded so the run still returns an
  answer, and wall can far exceed `N`. Set `RUSTDL_HARD_GLOBAL_DEADLINE=1` to hold
  the whole run to the deadline: conversion and preparation stop at it, and a
  parse still running then is abandoned (`parse_timed_out` in `--json`). The run
  then takes about `N`, and the answer may be empty (still sound, flagged
  incomplete, consistency unchecked).
- `--saturation-only` — skip the tableau entirely and report only the EL closure.

Any run that hits a bound prints a prominent `INCOMPLETE` warning to stderr.
Diagnostics: `RUSTDL_TRACE=1` (one stderr line per search/branch decision);
`RUSTDL_COUNTERS=1` with `--features counters` (per-rule call counts).

### Persistent incremental classification (experimental JSONL v1)

Run `rustdl incremental --jsonl` with one client per process. Send one
UTF-8 JSON object per line on stdin (maximum 256 MiB excluding the LF).
Persistence is in memory only. The service writes no session state to disk.
Read the flushed response on stdout before sending the next request.
Diagnostics use stderr. EOF ends the session. For example, send these lines
in order.

For repeated full snapshots, opt in with `rustdl incremental --jsonl --reuse-syntax`.
Syntax reuse applies only to whitelisted axiom kinds. Other kinds trigger a full parse.
The first input is fully parsed. On `replace`, the service compares complete
Functional Syntax blocks byte for byte and parses the header and changed
blocks on both sides. The scanner tries the next previously parsed block,
then uses a 64-byte lookup to find moved blocks. Both paths require an
exact byte match of the entire block. A successful `apply` clears the cached text. A rejected
request preserves the previous revision and cache.

The cache holds at most one source (up to 96 MiB and 250,000 blocks).
Any header change (prefixes, ontology or version IRI, ontology annotations,
or header whitespace) forces a full parse. Ambiguous duplicates, blank node syntax,
unsupported constructs and large edits can trigger a full parse. The
ordinary import rejection and 256 MiB request limit still apply. The
receipt's update kind describes reasoning reuse independently of parsing.
Callers that already have exact edits can continue using `apply`.

```jsonl
{"op":"init","functional_syntax":"Ontology(SubClassOf(<urn:A> <urn:B>) SubClassOf(<urn:X> <urn:Y>))"}
{"op":"apply","base_revision":1,"additions":"Ontology(SubClassOf(<urn:C> <urn:B>))","removals":"Ontology()"}
{"op":"stats"}
{"op":"replace","base_revision":2,"functional_syntax":"Ontology(SubClassOf(<urn:X> <urn:Y>))"}
{"op":"classify"}
```

Supply complete OWL Functional Syntax documents, including their own
prefixes. Flatten imports first. The service rejects import declarations
and does not resolve them. Use `Ontology()` for an empty batch.

- `init` creates revision 1 and returns a full snapshot. Start another
  process for a different session.
- `apply` removes exact annotated occurrences, then adds the supplied
  components. `replace` takes the entire new snapshot. Both require the
  current `base_revision` and return a patch. Successful writes advance
  once, including no-ops.
- `classify` returns the full current taxonomy. Pass the immediately
  preceding `base_revision` to replay the last patch. Other bases return
  a full snapshot. `stats` returns the last receipt without taxonomy rows.
  Neither read advances the revision.

Check `schema_version` (1) and `status` first. An `error` response includes
an error message and the unchanged revision (null before initialization).
On a stale write, read the current snapshot and reconcile before retrying.
After process or pipe failure, restart from a known complete source snapshot.
Revision numbers are local to one process.

On `ok`, a null top-level `base_revision` on a taxonomy response means
replace the whole taxonomy. For a patch, validate the base against your
cached revision, remove `retired` IRIs, then replace each supplied entry
in `rows`. Keys are class IRIs, values are arrays of transitive superclass
IRIs including self. `added` lists new classes. Replace `unsatisfiable`
and all status fields even for an empty patch. Unsatisfiable subjects
have empty rows and implicitly entail every live class. Recompute derived
views such as direct parents. Publish the new revision atomically.

Check `inconsistent`, `consistency_undetermined`, `dropped` (count) and
`completeness_guaranteed` before interpreting missing edges. An accepted
request can still have incomplete reasoning. The `receipt` is null until
the first edit. It reports the update route, rebuild reason when applicable,
row counts, batch conversion, compaction and session update time in
`elapsed_ms`, excluding parsing and response construction. For fresh updates
`receipt.update.reason` is one of `Removal`, `NoCleanBase`, `Fragment`,
`Conversion`, `EntityType`, `Unsupported`, `Global`, `LargeModule`, `Module` or
`Other`. Treat unknown reasons and update kinds (including `other`) as
diagnostics only. Always use the response status and taxonomy flags.

## Protégé plugin

rustdl runs as a Protégé Desktop reasoner.

**Install:** download `rustdl-protege-<version>.jar` from the
[latest release](https://github.com/MaastrichtU-IDS/rustdl/releases/latest), drop
it into Protégé's `plugins/` directory, and restart. Choose **rustdl** under
Reasoner ▸, then Reasoner ▸ Start reasoner.

**Computes (v1):** consistency, the inferred class hierarchy, unsatisfiable
classes, and class assertions (types / instances). Property hierarchies & values,
same/different individuals, disjointness, and complex-class-expression queries
return empty for now.

**Config** (JVM system property, else env var): `-Drustdl.bin=…` / `RUSTDL_BIN`
for a specific binary; `-Drustdl.timeout.seconds=…` / `RUSTDL_TIMEOUT_SECONDS`
(default 600) for the per-call timeout.

For experimental persistent class hierarchy updates, use
`-Drustdl.incremental=true` with a binary supporting `incremental --jsonl`.
The default remains one-shot classification. See the [plugin guide](docs/protege-plugin.md#incremental-class-hierarchy)
for buffering, recovery and limitations.

Requires Protégé 5.6.x (Java 11+). Build-from-source and the full contract:
[`protege/README.md`](protege/README.md), [`docs/protege-plugin.md`](docs/protege-plugin.md).

## Licensing

Dual-licensed [Apache-2.0](LICENSE-APACHE) **OR** [MIT](LICENSE-MIT). `horned-owl`
is LGPL-3.0; binaries that statically link it inherit LGPL-3.0 obligations for that
portion (see [`NOTICE`](NOTICE)). Contributions are accepted under the same dual
license; no separate CLA.
