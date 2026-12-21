"""One worker per sequence plus one new process per target. POSIX, Python 3.10+."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import signal
import subprocess
import sys
import time

BUILTINS = {"http://www.w3.org/2002/07/owl#" + s for s in ("Thing", "Nothing")}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def emit(**event):
    print(json.dumps(event, sort_keys=True), flush=True)


def prefix_map(source):
    # KM may publish lexical names from this snapshot instead of expanded IRIs.
    pairs = re.findall(r"(?m)^\s*Prefix\s*\(\s*([^:\s]*):\s*=\s*<([^>]+)>\s*\)", source)
    mapping = dict(pairs)
    if len(mapping) != len(pairs):
        raise ValueError("duplicate prefix")
    # Reject ambiguous literal IRIs that look like the document's abbreviated names.
    if mapping and re.search(r"<(?:" + "|".join(map(re.escape, mapping)) + "):", source):
        raise ValueError("ambiguous IRI scheme/prefix collision")
    return mapping


def canonical(engine, frame, rows, revision, prefixes):
    """Apply each engine's own delta protocol, then digest nontrivial named inclusions."""
    if frame.get("status") != "ok":
        raise ValueError("refused: " + str(frame.get("error"))[:240])
    if frame["revision"] != revision:
        raise ValueError("wrong revision")
    if engine == "km":
        def expand(iri):
            prefix, sep, local = iri.partition(":")
            return prefixes[prefix] + local if sep and prefix in prefixes else iri

        r = frame["result"]
        consistent = r["consistent"]
        if r.get("delta"):
            if r["base_revision"] != revision - 1:
                raise ValueError("stale KM delta")
            for row in r["rows"]:
                rows[expand(row["s"])] = [expand(o) for o in row["o"]]
        else:
            rows.clear()
            for s, p in r["subsumptions"]:
                rows.setdefault(expand(s), []).append(expand(p))
    else:
        r = frame
        consistent = not r["inconsistent"]
        if engine == "rustdl":
            if r["schema_version"] != 1 or r["base_revision"] != (None if revision == 1 else revision - 1):
                raise ValueError("stale RustDL delta or unrecognized schema")
            if r["consistency_undetermined"] or not r["completeness_guaranteed"]:
                raise ValueError("incomplete")
        elif r["incomplete"]:
            raise ValueError("incomplete")
        for s in r["retired"]:
            rows.pop(s, None)
        rows.update(r["rows"])
    if engine != "elk" and r["dropped"] != 0:
        raise ValueError("dropped axioms")
    names_unsat = r["unsatisfiable"]
    if engine == "km":
        names_unsat = [expand(s) for s in names_unsat]
    unsat = set(names_unsat) - BUILTINS
    digest = hashlib.sha256()
    digest.update(json.dumps([consistent, sorted(unsat) if consistent else []]).encode())
    pairs = 0
    if consistent:
        for s in sorted(rows):
            if s in BUILTINS or s in unsat:
                continue
            supers = sorted(set(rows[s]) - BUILTINS - {s})
            if supers:
                digest.update(json.dumps([s, supers]).encode())
                pairs += len(supers)
    # KM supplies only nontrivial pairs and unsatisfiable names, not the signature.
    signature = None
    if consistent and engine != "km":
        names = set(rows) - BUILTINS
        if not unsat <= names or any(p not in names and p not in BUILTINS for row in rows.values() for p in row):
            raise ValueError("taxonomy contains a dangling class")
        signature = sha(json.dumps(sorted(names)).encode())
    return dict(digest=digest.hexdigest(), pairs=pairs, unsat=len(unsat), consistent=consistent,
                signature=signature, classes=len(names) if signature else None)


def expire(*_):
    raise TimeoutError("per-frame deadline")


def run(engine, command, paths, settings, tag):
    results, rows = [], {}
    env = {k: v for k, v in os.environ.items() if not k.startswith(("KM_", "RUSTDL_", "RAYON_"))}
    env.update(RAYON_NUM_THREADS="1", KM_THREADS="1")
    worker = None
    try:
        for i, path in enumerate(paths):
            tag_step = dict(**tag, file=str(path), step=i if tag["mode"] == "session" else tag["target"])
            request = dict(op="replace" if i else "init", functional_syntax=path.read_text(encoding="utf-8"))
            if i:
                request["base_revision"] = i
            prefixes = prefix_map(request["functional_syntax"]) if engine == "km" else {}
            wire = json.dumps(request, ensure_ascii=False).encode() + b"\n"
            del request
            start = time.perf_counter_ns()
            if worker is None:
                worker = subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                          start_new_session=True)
            signal.setitimer(signal.ITIMER_REAL, settings.timeout)
            worker.stdin.write(wire)
            worker.stdin.flush()
            line = worker.stdout.readline()
            elapsed = (time.perf_counter_ns() - start) / 1e6
            signal.setitimer(signal.ITIMER_REAL, 0)
            if not line:
                raise ValueError("worker exited without response")
            frame = json.loads(line)
            answer = canonical(engine, frame, rows, i + 1, prefixes)
            emit(**tag_step, **answer, ms=round(elapsed, 3), sent=len(wire), received=len(line),
                 receipt=frame.get("receipt"), event="answer")
            results.append((answer["digest"], answer["signature"]))
            del frame, wire, line
    except (TimeoutError, KeyError, ValueError, OSError) as exc:
        emit(**tag_step, event="failure", error=str(exc)[:300])
    finally:
        signal.setitimer(signal.ITIMER_REAL, 0)
        if worker:
            try:
                worker.stdin.close()
            except BrokenPipeError:
                pass
            try:
                signal.setitimer(signal.ITIMER_REAL, 5)
                _, status, usage = os.wait4(worker.pid, 0)
            except TimeoutError:
                os.killpg(worker.pid, signal.SIGKILL)
                _, status, usage = os.wait4(worker.pid, 0)
            finally:
                signal.setitimer(signal.ITIMER_REAL, 0)
            worker.returncode = os.waitstatus_to_exitcode(status)
            worker.stdout.close()
            emit(**tag, event="process", cpu_s=usage.ru_utime + usage.ru_stime,
                 peak_rss_bytes=usage.ru_maxrss * (1 if sys.platform == "darwin" else 1024),
                 exit_code=worker.returncode)
            if worker.returncode:
                results.clear()
    return results


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--rustdl", required=True, type=Path)
    parser.add_argument("--km", required=True, type=Path)
    parser.add_argument("--robot", required=True, type=Path)
    parser.add_argument("--reps", default=1, type=int)
    parser.add_argument("--timeout", default=180, type=int)
    parser.add_argument("snapshots", nargs="+", type=Path)
    args = parser.parse_args()
    if args.reps < 1 or args.timeout < 1 or len(args.snapshots) < 2:
        parser.error("need positive reps and timeout and at least two snapshots")
    signal.signal(signal.SIGALRM, expire)
    adapter = Path(__file__).resolve().parent
    commands = {"rustdl": [str(args.rustdl.resolve()), "incremental", "--jsonl"],
                "km": [str(args.km.resolve()), "incremental-source"],
                "elk": ["java", "-XX:ActiveProcessorCount=1", "-Xmx6g", "-Xss8m",
                        "-cp", str(adapter) + os.pathsep + str(args.robot.resolve()), "ElkSession"]}
    for path in dict.fromkeys(args.snapshots):
        data = path.read_bytes()
        if re.search(rb"\bImport\s*\(", data):
            parser.error("flatten imports first")
        emit(event="snapshot", path=str(path), sha256=sha(data))
    del data
    emit(event="config", commands=commands, timeout=args.timeout,
         hashes={str(p): sha(p.read_bytes()) for p in (args.rustdl, args.km, args.robot, adapter/"ElkSession.class")})
    failed = False
    reference, vocabulary = {}, {}
    for rep in range(args.reps):
        order = list(commands)
        shift = rep % len(order)
        for engine in order[shift:] + order[:shift]:
            tag = dict(engine=engine, rep=rep)
            warm = run(engine, commands[engine], args.snapshots, args, dict(**tag, mode="session"))
            fresh = []
            for i, path in enumerate(args.snapshots):
                answer = run(engine, commands[engine], [path], args, dict(**tag, mode="fresh", target=i))
                fresh.append(answer[0] if answer else None)
            for i, expected in enumerate(fresh):
                if expected:
                    reference.setdefault(i, expected[0])
                    if expected[1]:
                        vocabulary.setdefault(i, expected[1])
                actual = warm[i] if i < len(warm) else None
                equal = bool(actual and actual == expected)
                agrees = bool(expected and reference[i] == expected[0])
                sig_ok = vocabulary[i] == expected[1] if expected and expected[1] else None
                emit(**tag, event="comparison", step=i, session_matches_fresh=equal,
                     fresh_matches_first_valid=agrees, signature_matches_first_available=sig_ok)
                failed |= not equal or not agrees or sig_ok is False
    return int(failed)


if __name__ == "__main__":
    sys.exit(main())
