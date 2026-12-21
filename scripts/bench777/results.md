# Full-snapshot comparison on 21 December 2026

RustDL PR #802 (1c27840), Kobayashi-Marust 2.1.0 and ELK 0.6.0 via ROBOT 1.9.11. The harness and raw measurements are in [PR #805](https://github.com/MaastrichtU-IDS/rustdl/pull/805). See the [replay instructions](README.md) for setup, source material and the comparison contract.

I built `rustdl-802` from 1c27840 with Cargo’s `--release` profile for the native `aarch64-apple-darwin` target. RustDL uses the macOS system allocator on this target. The mimalloc override applies only to musl builds. Compare CPU times only with the build target and allocator held constant.

I used macOS on Apple silicon, OpenJDK 21.0.12 and Python 3.15.2. Each engine was configured for one worker. The machine was shared, without CPU pinning. I ran no other local builds or tests concurrently. The replay order was RustDL/KM/ELK, KM/ELK/RustDL, then ELK/RustDL/KM. Each repetition started a new session and a separate cold worker at every revision. Each request carried a full snapshot, including the ORE edits. This measures client-visible response time, including process startup on cold calls and the adapter’s taxonomy traversal for ELK.

## Results

Update and fresh columns are pooled medians for the same target revisions, excluding the initial load. The three individual medians show run-to-run variation. CPU includes initialization through shutdown for a full persistent sequence. Peak RSS is the highest session worker measurement across three runs. JVM overhead is included.

| Workload | Engine (ELK via ROBOT/OWLAPI, full taxonomy walk) | Update ms | Median ms per run | Fresh ms (includes process or JVM startup) | Session CPU s | Peak MiB |
|---|---|---:|---|---:|---:|---:|
| GO-basic | RustDL | 624.852 | 614.218, 624.852, 649.815 | 1044.496 | 2.980 | 1465.0 |
| GO-basic | KM | 1338.434 | 1321.143, 1331.918, 1352.881 | 1464.695 | 5.240 | 1272.4 |
| GO-basic | ELK | 2956.673 | 2956.673, 2971.764, 2956.197 | 4185.284 | 19.619 | 2270.1 |
| ORE 10309 | RustDL | 0.151 | 0.157, 0.144, 0.148 | 2.873 | 0.004 | 7.5 |
| ORE 10309 | KM | 0.472 | 0.515, 0.471, 0.458 | 4.060 | 0.009 | 10.1 |
| ORE 10309 | ELK | 6.623 | 6.536, 6.742, 6.733 | 341.814 | 0.776 | 182.6 |
| ORE 9612 | RustDL | 12.986 | 12.918, 13.018, 12.986 | 53.665 | 0.193 | 115.8 |
| ORE 9612 | KM | 15.587 | 15.496, 15.266, 15.752 | 56.788 | 0.145 | 91.0 |
| ORE 9612 | ELK | 171.160 | 163.984, 179.507, 169.071 | 831.376 | 5.045 | 793.4 |

Sub-millisecond updates on ORE 10309 are sensitive to wall-clock noise on this shared, unpinned host. Ratios between those timings are unreliable.

## RustDL transitions

Rows reused and reclassified come from the first repetition. Response times are medians over all three repetitions.

| Sequence | Target | Path | Reused | Reclassified | Response ms |
|---|---|---|---:|---:|---:|
| GO-basic | 2026-05-19 | local | 48953 | 3014 | 624.852 |
| GO-basic | 2026-06-19 | local | 47292 | 4683 | 649.815 |
| GO-basic | 2026-08-05 | local | 48644 | 3342 | 619.740 |
| ORE 10309 | 01-names | local | 9 | 2 | 0.182 |
| ORE 10309 | 02-add | local | 10 | 1 | 0.152 |
| ORE 10309 | 03-mixed | local | 10 | 1 | 0.150 |
| ORE 10309 | 04-unsat | local | 10 | 1 | 0.143 |
| ORE 10309 | 05-role | local | 10 | 1 | 0.145 |
| ORE 10309 | 06-include | local | 10 | 1 | 0.141 |
| ORE 10309 | 07-retract | local | 10 | 1 | 0.130 |
| ORE 10309 | 08-retire | fresh | 0 | 9 | 0.260 |
| ORE 9612 | 01-names | local | 9158 | 2 | 13.377 |
| ORE 9612 | 02-add | local | 9159 | 1 | 13.027 |
| ORE 9612 | 03-mixed | local | 9159 | 1 | 12.966 |
| ORE 9612 | 04-unsat | local | 9159 | 1 | 13.006 |
| ORE 9612 | 05-role | local | 9159 | 1 | 12.963 |
| ORE 9612 | 06-include | local | 9159 | 1 | 12.882 |
| ORE 9612 | 07-retract | local | 9159 | 1 | 12.854 |
| ORE 9612 | 08-retire | fresh | 0 | 9158 | 47.939 |

## Interpretation

All 198 session answers agreed with fresh answers from the same engine, including 171 updates and 27 initializations. The common taxonomy digests agreed across engines and repetitions. All 132 RustDL and ELK class-signature checks passed. KM does not expose isolated names in its pairs output. ELK’s buffered flush does not identify how much state it reused.

- GO-basic covered March 25, May 19, June 19 and August 5, 2026. RustDL used local updates nine times. KM reported full classification on all nine updates because its compatible source identity check failed. This measures the default source workflow across releases. It cannot establish the relative speed of two incremental kernels. RustDL reported a median internal update time of 110 ms, versus 625 ms through the full snapshot protocol. Profile parsing, differencing and transport before attributing the gap.
- Across ORE, RustDL updated locally 42 times and rebuilt for all six retirements. KM reported 42 common-module updates and six exact reuses when role inclusion was retracted. On ORE 9612, median retirement cost was 47.94 ms for RustDL versus 15.29 ms for KM. The preceding return to an earlier state took 12.85 ms versus 2.26 ms. These are specific opportunities for better reuse. KM also had lower sequence CPU and peak RSS on that ontology.
- The two ORE bases use scripted edits. Results should not be extrapolated to all ORE ontologies. Three repetitions test repeatability on this host, not statistical significance.

## Evidence

Run the README commands with three repetitions in order GO-basic, ORE 10309, ORE 9612. The [GO log](runs/go.jsonl), [ORE 10309 log](runs/ore10309.jsonl) and [ORE 9612 log](runs/ore9612.jsonl) contain per-revision receipts, hashes and measurements. Local executable directories in config records have been shortened. Recompute summary metrics with `python3 summarize.py runs/go.jsonl` and likewise for each ORE log.
