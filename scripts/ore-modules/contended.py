"""Run short full-source replays concurrently. Requires RUSTDL_ORE_DIR."""

import argparse
import concurrent.futures
import os
from pathlib import Path
import subprocess
import time


def replay(job):
    arm, binary, pooled = job
    env = dict(os.environ, RUSTDL_COMPACT_SAT="1", RUSTDL_FINITE_INDEX="1",
               RUST_MIN_STACK="33554432")
    case = "replay_pooled_gaps" if pooled else "replay_short_gaps"
    result = subprocess.run([binary.resolve(), case, "--ignored", "--nocapture"],
                            stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
                            env=env, text=True)
    records = result.stdout.splitlines()
    ok = result.returncode == 0 and all(
        any(line.startswith(f"RESIDUAL {source} total={count} open=0 large_ms=300 reverse={order}")
            for line in records)
        for source, count in [(11196, 82), (11553, 72)]
        for order in ["false", "true"])
    if not ok:
        print(arm, [line for line in records if line.startswith("open ")] or records[-8:])
    return arm, ok


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("candidate", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--workers", type=int, default=12)
    parser.add_argument("--rounds", type=int, default=3)
    parser.add_argument("--pooled", action="store_true")
    args = parser.parse_args()
    if args.rounds < 1 or args.workers < 1 or (args.baseline and args.workers % 2):
        parser.error("use positive counts and even worker counts for comparisons")
    if not os.getenv("RUSTDL_ORE_DIR"):
        parser.error("set RUSTDL_ORE_DIR to the directory containing both ORE files")
    arms = [("candidate", args.candidate, args.pooled)]
    if args.baseline:
        arms.insert(0, ("baseline", args.baseline, args.pooled))
    failed = False
    for trial in range(args.rounds):
        start = time.monotonic()
        jobs = [arms[(i + trial) % len(arms)] for i in range(args.workers)]
        with concurrent.futures.ThreadPoolExecutor(args.workers) as executor:
            results = list(executor.map(replay, jobs))
        for name, _, _ in arms:
            counts = [ok for arm, ok in results if arm == name]
            print(f"round={trial + 1} {name} passed={sum(counts)}/{len(counts)} "
                  f"round_seconds={time.monotonic() - start:.2f}", flush=True)
            failed |= name == "candidate" and not all(counts)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
