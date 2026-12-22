# Incremental snapshot replay for #777

Replay identical, import-free OWL Functional Syntax (OFN) snapshots through three persistent sessions. Verify each revision against a new process for that engine and compare answers across engines. This measures a full-snapshot client workflow. It does not measure isolated reasoning kernels or a native small-edit API such as RustDL `apply`.

## Setup

Use a POSIX host (macOS or Linux), Python 3.10+, Java 17+ and a RustDL build with the #802 JSONL CLI. The tested combination is JDK 21, ROBOT 1.9.11 (bundled ELK 0.6.0), and [Kobayashi-Marust 2.1.0](https://github.com/bio-ontology-research-group/kobayashi-marust/releases/tag/v2.1.0). Check the native KM release asset against its published SHA256SUMS-km. Set KM to the executable and ROBOT to the standalone jar. Keep the downloaded inputs and binaries outside the checkout.

From the RustDL root, build the adapter into an isolated copy of the scripts. The source checkout stays clean.

```sh
cargo build --release --locked -p owl-dl-cli
export BIN="$PWD/target/release/rustdl"
export KM=/absolute/path/to/km
export ROBOT=/absolute/path/to/robot.jar
RUN=$(mktemp -d)
cp scripts/bench777/*.py scripts/bench777/*.java "$RUN/"
cd "$RUN"
javac -cp "$ROBOT" ElkSession.java
```

## Workloads

Use real GO-basic releases in chronological order. Preserve ontology and version IRIs. Some engines include these in reuse decisions. Record the input hashes because conversion may change serialization.

```sh
for d in 2026-03-25 2026-05-19 2026-06-19 2026-08-05; do
  curl -fLsS "https://release.geneontology.org/$d/ontology/go-basic.owl" -o "$d.owl" || exit 1
  java -Xmx5g -jar "$ROBOT" convert -i "$d.owl" -f ofn -o "$d.ofn" || exit 1
done
python3 replay.py --rustdl "$BIN" --km "$KM" --robot "$ROBOT" --reps 3 \
    2026-*.ofn > go.jsonl 2> go.log
```

For ORE 2015, set POOL to the extracted pool_sample directory. Run each sequence separately. The generator expects OFN with two or more unannotated full-IRI class declarations on separate lines, as found in these two EL inputs. It refuses to overwrite a sequence. An edit adds isolated names, followed by a subclass addition, mixed replacement, unsatisfiability, a role restriction, a role inclusion and its retraction, then retirement of all test names. These are synthetic edits on real bases, not observed release histories.

```sh
for id in 10309 9612; do
  python3 edits.py "$POOL/files/ore_ont_$id.owl" "ore$id" || exit 1
  python3 replay.py --rustdl "$BIN" --km "$KM" --robot "$ROBOT" --reps 3 \
      "ore$id"/*.ofn > "ore$id.jsonl" 2> "ore$id.log" || exit 1
done
```

## Measurement boundaries

- `replay.py` starts one process per engine and sequence, followed by a separate new process per snapshot. Fresh means a cold session initialized from that snapshot using the same API. Rotate engine order across repetitions. Use an otherwise idle machine, at least three repetitions and a common per-response timeout (`--timeout`, default 180 seconds). Keep one-repetition runs for correctness smoke checks only.
- Each `answer.ms` covers writing a prepared JSONL request through reading the complete response, including process startup on init, parsing, classification, serialization and transport. Source loading into Python, request construction, response parsing and digesting are outside. Separate session init, replacements and fresh init. Java startup, JIT, garbage collection and the adapter's full taxonomy walk contribute to ELK latency. A ratio to cold fresh init includes startup savings.
- The process records give worker user plus system CPU seconds and peak RSS bytes for the whole process lifetime. They exclude the Python driver. Rayon and KM request one thread, ELK has one worker, the JVM sees one processor and uses a 6 GiB heap cap. This does not enforce CPU affinity or a common memory limit.
- RustDL uses `incremental --jsonl`, KM uses `incremental-source` with its ordinary source route. Each replace names the last revision. Check RustDL's receipt update kind and reuse count, and KM's meaningful_incremental_update, strategy, fallback_reason and reuse counters. KM may rebuild or reuse a prior full answer. ELK uses a buffered OWLAPI reasoner with incremental mode enabled, computes exact axiom set differences, flushes once and emits changed rows. An ELK flush does not prove reuse. Its receipt counts axiom edits only.
- JSONL includes file and binary hashes, commands, bytes transferred, raw receipts, answer digests and comparisons. A nonzero exit indicates at least one failed check or invalid run. Keep refusals, timeouts, drops, incompleteness and disagreements visible. Inspect stderr before interpreting timings. Do not rank incomplete or failed runs.

## Comparison contract

For consistent snapshots, compare unsatisfiable named classes and every non-reflexive named superclass pair for satisfiable subjects, including both directions of equivalence. Exclude owl:Thing and owl:Nothing from the named graph. For inconsistency compare only the verdict. The client reconstructs changed rows and removes retired names before hashing. RustDL and ELK also compare the class signature, including isolated names. KM's public pairs omit isolated names, so its signature check is null. The harness handles KM's abbreviated names through ordinary one-line OFN Prefix declarations. Avoid escaped local names or documents using a prefix as an absolute IRI scheme. Inputs must be trusted, flattened OFN.

`session_matches_fresh` checks the same engine at the same revision. `fresh_matches_first_valid` compares the common answer against the first valid fresh result at that step across all engines and repetitions. `signature_matches_first_available` compares available vocabularies separately. Agreement is a differential check, not an independent proof of correctness.

## Summarizing a run

Run these commands from the temporary directory used above.

```sh
for f in go.jsonl ore10309.jsonl ore9612.jsonl; do
  python3 summarize.py "$f" > "$f.summary" || exit 1
done
```

The summary rejects missing comparisons, mismatches and worker failures. It pools response times across repetitions and steps for each engine. Fresh target latency excludes the initial snapshot. Sequence CPU includes it. Peak RSS is the largest observed session worker RSS. Inspect update paths before interpreting the medians, especially when only one engine reuses work. The original JSONL preserves the per-step measurements.

## Initial correctness check

With RustDL at 1c27840, the versions above and `--reps 1`, the four GO snapshots and two nine-snapshot ORE sequences produced 66 matching session/fresh comparisons. All three engines agreed on the common answers. RustDL and ELK also agreed on the named class sets. RustDL used local updates on all three GO transitions and 14 of 16 ORE transitions, rebuilding on both final retirements. KM reported a full classification for each GO transition because it could not find a compatible base with exact source identities. Its ORE updates reported reuse. These runs verified the harness under concurrent load. Use dedicated runs for performance comparisons.
