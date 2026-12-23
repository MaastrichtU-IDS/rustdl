# Experimental classification clocks (#820)

The default classifier uses elapsed wall time. To give a probe its full local allowance when a worker is descheduled, run

```sh
RUSTDL_CLASSIFY_CPU_PAIRS=1 rustdl classify --json --global-timeout-ms 30000 input.ofn
```

| Environment variable | Local budgets affected |
| --- | --- |
| `RUSTDL_CLASSIFY_CPU_PAIRS=1` | Class satisfiability checks, tier walk, defined-superclass and same-tier sweeps, including the sweep fallback, and timed n² classification |
| `RUSTDL_CLASSIFY_CPU_LABELS=1` | Per-class label-cache builds and the optional adaptive cache probe |

Only the literal value `1` enables each switch. They can be used independently or together. They do not change budget values, enable an absent local deadline, or change which probes receive a fresh allowance. In particular, a wedge probe and a subsequent main-tableau call each get their own local budget.

The global classification deadline and `RUSTDL_LABEL_CACHE_TOTAL_MS` remain wall-clock limits. Either can stop a probe that still has CPU time left. Preparation, parsing, consistency checks outside the local probes and timing diagnostics retain their existing clocks. Checks are cooperative, so work between checks and result construction can overshoot a deadline. Use a global deadline when elapsed latency matters.

## Implementation and limits

On Linux and macOS the worker samples `CLOCK_THREAD_CPUTIME_ID`. Other targets use wall time. A failed clock read falls back to elapsed wall time at that check. Clock resolution depends on the OS. CPU time still varies with hardware, compiler, cache contention and the work a search performs. This mode does not guarantee reproducible answers.

The classifier schedules whole synchronous probes. A worker establishes a clock scope **inside** its job and drops it before reusing the worker. Stack growth stays on the same thread. A sub-budget uses the same clock as its parent probe. The implementation projects elapsed worker CPU onto the probe's initial instant so existing search interfaces can carry local deadlines. Every check also observes the independent outer wall deadline. If probes ever move across workers or delegate work, revisit this accounting before enabling it there.

For comparisons, keep the binary, ontology, thread count, limits and load fixed across clock settings. Inspect `incomplete` and the cut count alongside the answer. A cache miss can fall through to a complete probe. Only an actual decision cut contributes to the classification timeout count.
