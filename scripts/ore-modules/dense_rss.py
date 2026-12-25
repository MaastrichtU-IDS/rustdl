"""Compare peak RSS and verified rows in alternating standalone test processes."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import sys


def measure(binary):
    env = dict(os.environ, RUSTDL_COMPACT_SAT="1", RUSTDL_FINITE_INDEX="1",
               RUST_MIN_STACK="33554432")
    with subprocess.Popen([binary.resolve(), "replay_dense_roots", "--ignored", "--nocapture"],
                          env=env, stdout=subprocess.PIPE, text=True) as process:
        output = process.stdout.read()
        _, status, usage = os.wait4(process.pid, 0)
        process.returncode = os.waitstatus_to_exitcode(status)
    rows = [line.split() for line in output.splitlines() if line.startswith("DENSE ")]
    if len(rows) != 12 or process.returncode:
        raise RuntimeError(f"{binary} failed or did not run all trials\n{output}")
    expected = {"UBERON_0001999": 106, "UBERON_0010956": 95}
    trials = {}
    for _, root, ms, reverse, checked, _ in rows:
        key = (root.rsplit("/", 1)[-1], ms, reverse)
        trials[key] = int(checked.split("=")[1]) == expected[key[0]]
    if len(trials) != 12:
        raise ValueError("Duplicate trial")
    mib = usage.ru_maxrss / (2**20 if sys.platform == "darwin" else 1024)
    return mib, sum(trials.values())


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("baseline", type=Path)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--rounds", type=int, default=3)
    args = parser.parse_args()
    if args.rounds < 1 or sys.platform not in ("linux", "darwin"):
        parser.error("Use a positive round count on Linux or macOS")
    results = {"baseline": [], "candidate": []}
    for i in range(args.rounds):
        for arm in list(results)[::1 if i % 2 == 0 else -1]:
            rss, checked = measure(getattr(args, arm))
            results[arm].append(rss)
            print(f"{arm} round={i+1} peak_mib={rss:.2f} verified={checked}/12", flush=True)
    for arm, peaks in results.items():
        print(f"{arm} median_peak_mib={statistics.median(peaks):.2f}")
