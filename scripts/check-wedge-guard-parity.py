"""Compare complete guard-off classify stdout byte for byte (Refs #754).

Use the same build profile for both executables. A 0 ms pair timeout still
leaves a 200 ms sweep limit, so use an explicit large, finite budget. Fail
on incomplete runs even if their bytes match.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess


def classify(binary, ontology):
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}
    env.update(RAYON_NUM_THREADS="1", RUSTDL_WEDGE_EQUAL_PARENT_LABELS="0",
               RUSTDL_LABEL_CACHE_TIMEOUT_MS="0")
    raw = subprocess.check_output(
        [binary.resolve(), "classify", "--json", "--pair-timeout-ms", "10000", ontology],
        env=env,
    )
    if json.loads(raw)["incomplete"]:
        raise SystemExit(f"{binary} {ontology}: incomplete classification")
    return raw


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("base", type=Path)
    parser.add_argument("head", type=Path)
    parser.add_argument("ontologies", nargs="+", type=Path)
    args = parser.parse_args()
    for ontology in args.ontologies:
        base = classify(args.base, ontology)
        head = classify(args.head, ontology)
        if base != head:
            a, b = json.loads(base), json.loads(head)
            fields = sorted(k for k in a.keys() | b.keys() if a.get(k) != b.get(k))
            raise SystemExit(f"{ontology}: stdout differs, changed fields {fields}")
        print(hashlib.sha256(head).hexdigest(), ontology, flush=True)


if __name__ == "__main__":
    main()
