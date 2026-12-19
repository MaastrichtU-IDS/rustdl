#!/usr/bin/env python3
"""#363 F: the mutant registry's staleness guard.

Every stored mutant patch (scripts/mutants/*.patch, scripts/gen/mutants/*.patch) must have
exactly one row in scripts/mutants/registry.tsv, the row's base must match the patch header's
`# base:`, and the patch must still `git apply --check` on the checked-out tree. A patch that
no longer applies is STALE: it can be neither caught nor uncaught, so CI fails here instead of
the kill matrix silently shrinking. No build; seconds.

Fixing a STALE row: 3-way rebase the patch onto the new main (`git apply -3`, resolve so the
planted fault keeps its meaning), set `# base:` to the new commit, add a `# rebased:` line
saying what changed in the mapping, and update the row's base.

Usage: scripts/mutants/check_registry.py [--repo DIR]
"""

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

DIRS = ("scripts/mutants", "scripts/gen/mutants")
COLUMNS = ["patch", "id", "base", "layer", "expect", "killed_by", "verdict", "reason", "reviewer"]


def header_field(text: str, name: str) -> str | None:
    m = re.search(rf"^# {name}: (\S+)", text, re.M)
    return m.group(1) if m else None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--repo", default=".", help="repository root (default: .)")
    args = ap.parse_args()
    repo = Path(args.repo)
    reg = repo / "scripts/mutants/registry.tsv"
    errors: list[str] = []

    with reg.open(newline="") as f:
        rows = list(csv.DictReader((l for l in f if not l.startswith("#")), delimiter="\t"))
    if rows and list(rows[0].keys()) != COLUMNS:
        errors.append(f"registry columns {list(rows[0].keys())} != {COLUMNS}")
    seen: dict[str, dict] = {}
    for r in rows:
        if r["patch"] in seen:
            errors.append(f"{r['patch']}: two registry rows")
        seen[r["patch"]] = r

    on_disk = sorted(str(p.relative_to(repo)) for d in DIRS for p in (repo / d).glob("*.patch"))
    for p in on_disk:
        if p not in seen:
            errors.append(f"{p}: no registry row")
    for p in seen:
        if p not in on_disk:
            errors.append(f"{p}: registry row but no patch")

    stale = []
    for p in on_disk:
        if p not in seen:
            continue
        text = (repo / p).read_text()
        base = header_field(text, "base")
        if base is None:
            errors.append(f"{p}: no '# base:' header")
        elif seen[p]["base"] != base:
            errors.append(f"{p}: registry base {seen[p]['base']} != header base {base}")
        ok = subprocess.run(
            ["git", "-C", str(repo), "apply", "--check", p], capture_output=True, text=True
        )
        if ok.returncode != 0:
            stale.append(p)
            errors.append(f"{p}: STALE, no longer applies:\n    " + ok.stderr.strip().replace("\n", "\n    "))

    for e in errors:
        print(f"error: {e}", file=sys.stderr)
    print(f"{len(on_disk)} mutant patches, {len(rows)} registry rows, {len(stale)} stale, "
          f"{len(errors)} errors")
    return 1 if errors else 0


if __name__ == "__main__":
    sys.exit(main())
