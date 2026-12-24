"""Compare `classify --json` with the stored answers of d426100d (0.8.1 reasoner code).
Usage: python3 check.py RUSTDL [--pair-timeout-ms N]   Record: python3 check.py --record RUSTDL
Reports facts lost (an unsatisfiable class counts as having every superclass), files newly
`incomplete`, and timeouts (20 s). Timing varies: rerun a reported file 3 times on its own."""
import glob, json, os, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
H = os.path.dirname(os.path.abspath(__file__)); E = {**{k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}, "RAYON_NUM_THREADS": "1"}
def facts(j):
    if not j["consistent"]: return ["INCONSISTENT"]
    g = {}
    for a, b in j["direct_subsumptions"]: g.setdefault(a, set()).add(b)
    for e in j["equivalent_groups"]:
        for a in e: g.setdefault(a, set()).update(c for c in e if c != a)
    out = {"unsat " + c for c in j["unsatisfiable"]}
    for a in list(g):
        seen, st = set(), list(g[a])
        while st:
            c = st.pop()
            if c not in seen: seen.add(c); st += g.get(c, ())
        out |= {f"{a} {c}" for c in seen if c != a}
    return sorted(out)
def run(f):
    try: j = json.loads(subprocess.run([rustdl, "classify", "--json", *extra, f], capture_output=True, text=True, timeout=20, env=E).stdout)
    except subprocess.TimeoutExpired: return None
    return {"incomplete": j["incomplete"], "facts": facts(j)}
rec = sys.argv[1] == "--record"; rustdl, *extra = sys.argv[2 if rec else 1:]
files = sorted(glob.glob(H + "/*/*.ofn")); 
with ThreadPoolExecutor(max(1, (os.cpu_count() or 4) // 2)) as ex: new = {os.path.relpath(f, H): r for f, r in zip(files, ex.map(run, files))}
if rec: json.dump(new, open(H + "/expected.json", "w"), indent=0, sort_keys=True); print(len(new), "recorded"); sys.exit()
exp = json.load(open(H + "/expected.json")); bad = 0
for f, o in exp.items():
    n = new[f]
    if o is None: continue
    if n is None: print("TIMEOUT", f); bad += 1; continue
    if n["facts"] != ["INCONSISTENT"]:
        lost = [x for x in o["facts"] if x not in n["facts"] and "unsat " + x.split(" ")[0] not in n["facts"]]
        if lost: print("LOST", f, lost[:3]); bad += 1; continue
    if n["incomplete"] and not o["incomplete"]: print("NEWLY INCOMPLETE", f); bad += 1
print(len(exp), "files,", bad, "problems"); sys.exit(bool(bad))
