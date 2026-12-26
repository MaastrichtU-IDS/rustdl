#!/usr/bin/env python3
"""Matched, pinned rustdl classify runs with a machine-readable record.

usage: matched.py OUTDIR --arms NAME=BINARY[:on] ... --inputs FILE ... --cores 32-35
                  [--global-ms N] [--pair-ms N] [--reps N] [--jobs N] [--contention]

One process per core (taskset), one Rayon thread. Arm order rotates per input and
repeat. RUSTDL_* variables from the caller are dropped; ':on' adds the finite-fallback
switches. A run whose cores are shared with other work must be marked --contention.
"""
import argparse, concurrent.futures as cf, csv, hashlib, json, os, pathlib, queue, re, subprocess, time, shutil, tempfile

ON = {k: "1" for k in """RUSTDL_FINITE_LABELS RUSTDL_SAT_WITNESS RUSTDL_FINITE_COVER RUSTDL_FINITE_WALK
RUSTDL_FINITE_INDEX RUSTDL_VERIFY_INDEX RUSTDL_COMPACT_SAT RUSTDL_PARENT_RETRY RUSTDL_WALK_ORDER
RUSTDL_SHARED_PAIR_BUDGET RUSTDL_LOCAL_PROBE RUSTDL_POSITIVE RUSTDL_INVERSE_CHAINS RUSTDL_LARGE_PROBE
RUSTDL_TRACE_PAIRS RUSTDL_AUDIT_TRUST RUSTDL_TIMING RUSTDL_TRACE_EVIDENCE""".split()}
FIELDS = """arm source binary_sha256 input input_sha256 rep core jobs contention global_ms pair_ms exit
wall_s cpu_s rss_mib load1 consistent incomplete completeness_guaranteed trusted_sat_refutations
timeout_markers unvisited frontier pair_cuts rows unsat groups content_sha256""".split()

def sha(p):
    h = hashlib.sha256()
    with open(p, "rb") as f:
        for b in iter(lambda: f.read(1 << 20), b""):
            h.update(b)
    return h.hexdigest()

def cores(s):
    return [c for p in s.split(",") for c in range(int(p.split("-")[0]), int(p.split("-")[-1]) + 1)]

def main():
    a = argparse.ArgumentParser()
    a.add_argument("out"); a.add_argument("--arms", nargs="+", required=True)
    a.add_argument("--inputs", nargs="+", required=True); a.add_argument("--cores", required=True)
    a.add_argument("--global-ms", type=int, default=0); a.add_argument("--pair-ms", type=int, default=0)
    a.add_argument("--reps", type=int, default=1); a.add_argument("--jobs", type=int, default=0)
    a.add_argument("--contention", action="store_true"); o = a.parse_args()
    out = pathlib.Path(o.out); out.mkdir(parents=True, exist_ok=False)
    pool = queue.Queue(); cs = cores(o.cores)[: o.jobs or None]
    for c in cs: pool.put(c)
    arms = {}
    for x in o.arms:
        n, b = x.split("=", 1); on = b.endswith(":on"); b = b.removesuffix(":on")
        src = pathlib.Path(b).with_name("SOURCE")
        arms[n] = (b, on, src.read_text().strip() if src.exists() else "", sha(b))
    ish = {i: sha(i) for i in o.inputs}

    ram = pathlib.Path(tempfile.mkdtemp(prefix="matched-", dir="/dev/shm"))
    def run(t):
        arm, inp, rep = t; b, on, src, bs = arms[arm]; core = pool.get()
        env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}
        env["RAYON_NUM_THREADS"] = "1"; env.update(ON if on else {})
        cmd = ["taskset", "-c", str(core), b, "classify", "--json"]
        if o.global_ms: cmd += ["--global-timeout-ms", str(o.global_ms)]
        if o.pair_ms: cmd += ["--pair-timeout-ms", str(o.pair_ms)]
        name = f"{pathlib.Path(inp).stem}-{arm}-{rep}"; stem = ram / name; load = os.getloadavg()[0]
        try:
            with open(f"{stem}.json", "wb") as fo, open(f"{stem}.log", "wb") as fe:
                t0 = time.monotonic(); p = subprocess.Popen(cmd + [inp], stdout=fo, stderr=fe, env=env)
                cap = (o.global_ms / 1000 * 1.3 + 30) if o.global_ms else 1800
                while True:
                    pid, st, ru = os.wait4(p.pid, os.WNOHANG)
                    if pid: break
                    if time.monotonic() - t0 > cap: p.kill()
                    time.sleep(0.01)
                wall = time.monotonic() - t0; p.returncode = os.waitstatus_to_exitcode(st)
        finally:
            pool.put(core)
        # Output goes to memory while timing: the trace makes ~100,000 small writes, and on a network
        # disk those cost 10 s for a 0.3 s run (seen 2026-12-26). Moved to OUTDIR afterwards.
        for x in ("json", "log"): shutil.move(f"{ram / name}.{x}", f"{out / name}.{x}")
        stem = out / name
        r = dict(arm=arm, source=src, binary_sha256=bs, input=pathlib.Path(inp).name, input_sha256=ish[inp], rep=rep,
                 core=core, jobs=len(cs), contention=o.contention, global_ms=o.global_ms, pair_ms=o.pair_ms,
                 exit=p.returncode, wall_s=round(wall, 2), cpu_s=round(ru.ru_utime + ru.ru_stime, 2),
                 rss_mib=round(ru.ru_maxrss / 1024), load1=round(load, 1))
        try:
            j = json.load(open(f"{stem}.json"))
            for k in "consistent incomplete completeness_guaranteed trusted_sat_refutations".split(): r[k] = j.get(k)
            key = {k: sorted(json.dumps(x, sort_keys=True) for x in j[k]) for k in ("unsatisfiable", "equivalent_groups", "direct_subsumptions")}
            r.update(unsat=len(key["unsatisfiable"]), groups=len(key["equivalent_groups"]), rows=len(key["direct_subsumptions"]),
                     content_sha256=hashlib.sha256(json.dumps([j["consistent"], key], sort_keys=True).encode()).hexdigest()[:16])
        except (ValueError, KeyError): pass
        log = open(f"{stem}.log", errors="replace").read()
        k = re.search(r"(\d+) class pair\(s\) hit", log)
        r["timeout_markers"] = k[1] if k else 0
        m = re.search(r"WALK_STOPS unvisited=(\d+) frontier=(\d+) pair_cuts=(\d+)", log)
        if m: r.update(unvisited=m[1], frontier=m[2], pair_cuts=m[3])
        return r

    names = list(arms)
    todo = [(names[(k + i + rep) % len(names)], inp, rep) for rep in range(o.reps) for i, inp in enumerate(o.inputs) for k in range(len(names))]
    with open(out / "results.csv", "w", newline="") as f, cf.ThreadPoolExecutor(len(cs)) as ex:
        w = csv.DictWriter(f, FIELDS); w.writeheader()
        for r in ex.map(run, todo):
            w.writerow(r); f.flush()
            print(*(f"{k}={r.get(k)}" for k in "input arm rep exit wall_s cpu_s rss_mib incomplete timeout_markers unvisited pair_cuts rows content_sha256".split()), flush=True)

if __name__ == "__main__":
    main()
