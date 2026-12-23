"""Differential replay for #777. Compare live JSONL responses including errors."""
import argparse
from contextlib import ExitStack
import json
import os
from pathlib import Path
import random
import subprocess


def requests(rng, steps):
    prefix = "Prefix(:=<urn:a:>)"
    records = [f"Declaration(Class(:C{i}))" for i in range(64)]
    records += [f"SubClassOf(:C{i} :C{i+1})" for i in range(63)]
    # Same 64-byte lookup key, varying tail. Moved blocks must match in full.
    anchor = "x" * 68
    records += [f'SubClassOf(Annotation(rdfs:label "{anchor}{i}") :C{i} :C63)'
                for i in range(8)]
    # Force a collision at a moved boundary, with a different logical tail.
    records.insert(0, f'SubClassOf(Annotation(rdfs:label "moved{anchor}old") :C63 :C0)')
    revision = 0
    for step in range(steps + 1):
        action = rng.randrange(12) if step else -1
        i, j = rng.sample(range(64), 2)
        if step == 1:  # unchanged
            action = -1
        elif step == 2:  # moved
            records.append(records.pop(0))
            action = -1
        elif step == 3:  # move again and edit after the lookup key
            records.insert(0, records.pop().replace(":C63 :C0", ":C63 :C1"))
            action = -1
        elif action == 0:
            rng.shuffle(records)
        elif action == 1:
            records.insert(i, records.pop(j))
        elif action == 2:
            records.insert(i, records[j])
        elif action == 3 and len(records) > 80:
            records.pop(i)
        elif action == 4:
            prefix = rng.choice(["Prefix(:=<urn:a:>)", "Prefix(:=<urn:b:>)"])
        elif action in (5, 6):
            records[i] = f"SubClassOf(:C{i} :C{j})"
        elif action == 7:
            records[i] = f'AnnotationAssertion(rdfs:label :C{i} "α#({j})")'
        elif action == 8:
            records[i] = f"EquivalentClasses(:C{i} ObjectIntersectionOf(:C{j} :C63))"
        separator = rng.choice([" ", "\n\n", "\r\n", "\n# moved (block)\n"])
        if step <= 3:
            separator = "\n\n"
        text = prefix + "\nOntology(" + separator.join(records) + ")"
        if action == 9:
            text = text[:-1]
        request = dict(op="replace" if step else "init", functional_syntax=text)
        if step:
            request["base_revision"] = revision - int(action == 10)
        yield request, "error" if action in (9, 10) else "ok"
        if action not in (9, 10):
            revision += 1


def reply(proc, request):
    proc.stdin.write(json.dumps(request) + "\n")
    proc.stdin.flush()
    result = json.loads(proc.stdout.readline())
    if result.get("receipt"):
        del result["receipt"]["elapsed_ms"]
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--steps", type=int, default=128)
    parser.add_argument("--seeds", type=int, default=16)
    args = parser.parse_args()
    errors = 0
    for seed in range(args.seeds):
        with ExitStack() as stack:
            clients = [
                stack.enter_context(subprocess.Popen(
                    [args.binary.resolve(), "incremental", "--jsonl", *flags],
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True,
                    env=dict(os.environ, RAYON_NUM_THREADS="1"),
                )) for flags in ([], ["--reuse-syntax"])
            ]
            for step, (req, expected) in enumerate(requests(random.Random(seed), args.steps)):
                a, b = [reply(p, req) for p in clients]
                # Receipt counts reused classifications. The Rust layout
                # test separately pins the actual byte skips and hit ranges.
                if step in (1, 2) and b["receipt"]["reused"] <= 0:
                    raise SystemExit(f"no reuse at seed {seed}, step {step}")
                if a != b:
                    raise SystemExit(f"mismatch at seed {seed}, step {step}: {a} vs {b}")
                if a["status"] != expected:
                    raise SystemExit(f"unexpected status at seed {seed}, step {step}: {a}")
                errors += a["status"] == "error"
            for proc in clients:
                proc.stdin.close()
                if proc.wait(timeout=10):
                    raise SystemExit(f"child failed at seed {seed}")
    total = args.seeds * (args.steps + 1)
    print(f"{total} matching responses ({total-errors} successful, {errors} errors)")


if __name__ == "__main__":
    main()
