"""Summarize one completed replay, refusing failed or unmatched samples."""
import argparse
from collections import Counter
import json
from statistics import median

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("log", type=argparse.FileType("r"))
args = parser.parse_args()
events = [json.loads(line) for line in args.log]
engines = ("rustdl", "km", "elk")
checks = [e for e in events if e["event"] == "comparison"]
if not checks or any(e["event"] == "failure" for e in events):
    parser.error("missing comparisons or reported failure")
for e in checks:
    if (not e["session_matches_fresh"] or not e["fresh_matches_first_valid"]
            or e.get("signature_matches_first_available") is False):
        parser.error(f"failed comparison: {e}")
reps = range(1 + max(e["rep"] for e in checks))
steps = range(1 + max(e["step"] for e in checks))
expected = {(r, i) for r in reps for i in steps}
if len(steps) < 2 or len([e for e in events if e["event"] == "config"]) != 1:
    parser.error("expected a single replay with updates")


def indexed(records, key, required):
    result = {key(e): e for e in records}
    if set(result) != required or len(result) != len(records):
        parser.error("duplicate or missing records")
    return result


report = {}
for engine in engines:
    data = [e for e in events if e.get("engine") == engine]
    indexed([e for e in data if e["event"] == "comparison"],
            lambda e: (e["rep"], e["step"]), expected)
    answers = indexed([e for e in data if e["event"] == "answer"],
                      lambda e: (e["rep"], e["step"], e["mode"]),
                      {(r, i, mode) for r, i in expected for mode in ("session", "fresh")})
    workers = indexed([e for e in data if e["event"] == "process"],
                      lambda e: (e["rep"], e["mode"], e.get("target")),
                      {(r, "session", None) for r in reps} | {(r, "fresh", i) for r, i in expected})
    if any(p["exit_code"] for p in workers.values()):
        parser.error(f"{engine} worker failed")
    sessions = [workers[r, "session", None] for r in reps]
    report[engine] = dict(
        repetitions=len(reps), updates_per_rep=len(steps)-1,
        init_ms_median=median(answers[r, 0, "session"]["ms"] for r in reps),
        update_ms_median=median(answers[r, i, "session"]["ms"] for r, i in expected if i),
        fresh_target_ms_median=median(answers[r, i, "fresh"]["ms"] for r, i in expected if i),
        session_cpu_s_median=median(p["cpu_s"] for p in sessions),
        fresh_sequence_cpu_s_median=median(
            sum(workers[r, "fresh", i]["cpu_s"] for i in steps) for r in reps),
        session_peak_mib_max=max(p["peak_rss_bytes"] for p in sessions) / 2**20,
    )
    receipts = [answers[r, i, "session"]["receipt"] for r, i in expected if i]
    if engine == "rustdl":
        report[engine]["update_paths"] = Counter(
            (v or {}).get("update", {}).get("kind", "unknown") for v in receipts)
    if engine == "km":
        report[engine]["update_paths"] = Counter(
            "incremental" if (v or {}).get("meaningful_incremental_update")
            else (v or {}).get("fallback_reason") or "other" for v in receipts)
print(json.dumps(report, indent=2))
