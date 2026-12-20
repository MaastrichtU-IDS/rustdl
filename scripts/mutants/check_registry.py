#!/usr/bin/env python3
"""#363 F: the mutant registry's staleness guard.

Every stored mutant patch (scripts/mutants/*.patch, scripts/gen/mutants/*.patch) must have
exactly one row in scripts/mutants/registry.tsv, the row's base must match the patch header's
`# base:`, and the patch must still `git apply --check` on the checked-out tree. A patch that
no longer applies is STALE: it can be neither caught nor uncaught, so CI fails here instead of
the kill matrix silently shrinking. No build; seconds.

Only the first token of `# base:` is read (some headers add a note after it, e.g.
`# base: 0c57c710 (#647 merged)`); the registry's base column holds that token. Rows are
tab-separated with no quoting (`#` lines are comments) and must have exactly the header's
columns. Every `.patch` or `.diff` file anywhere under the two directories counts: one
in a subdirectory, or a `.diff`, is an error (the replay scripts read only top-level
`*.patch`).

Fixing a STALE row: 3-way rebase the patch onto the new main (`git apply -3`, resolve so the
planted fault keeps its meaning), set `# base:` to the new commit, add a `# rebased:` line
saying what changed in the mapping, and update the row's base.

Usage: scripts/mutants/check_registry.py [--repo DIR]   (default: this checkout)
"""

import argparse
import csv
import re
import subprocess
import sys
from pathlib import Path

DIRS = ("scripts/mutants", "scripts/gen/mutants")
COLUMNS = [
    "patch", "id", "base", "layer", "expect", "killed_by", "measured_at", "verdict", "reason",
    "reviewer",
]
# The legend in registry.tsv: killed_by is '-' (unmeasured) or comma-joined tokens from KILLERS.
KILLERS = {"CI-net-full", "CI-net-defaults", "default-tests", "laws", "gen-detect", "none"}


def header_field(text: str, name: str) -> str | None:
    m = re.search(rf"^# {name}: (\S+)", text, re.M)
    return m.group(1) if m else None


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    here = Path(__file__).resolve().parents[2]
    ap.add_argument("--repo", default=str(here), help=f"repository root (default: {here})")
    args = ap.parse_args()
    repo = Path(args.repo)
    reg = repo / "scripts/mutants/registry.tsv"
    errors: list[str] = []

    with reg.open(newline="") as f:
        lines = [l for l in f if not l.startswith("#")]
    table = list(csv.reader(lines, delimiter="\t", quoting=csv.QUOTE_NONE))
    if not table or table[0] != COLUMNS:
        errors.append(f"registry header {table[0] if table else None} != {COLUMNS}")
        table = [COLUMNS]
    rows = []
    for n, cells in enumerate(table[1:], start=2):
        if len(cells) != len(COLUMNS):
            errors.append(f"registry data row {n}: {len(cells)} columns, want {len(COLUMNS)}")
            continue
        row = dict(zip(COLUMNS, cells))
        if row["measured_at"] != "-" and not re.fullmatch(r"[0-9a-f]{40}", row["measured_at"]):
            errors.append(f"{row['patch']}: measured_at must be '-' or a full commit sha")
        if (row["measured_at"] == "-") != (row["killed_by"] == "-"):
            errors.append(f"{row['patch']}: killed_by and measured_at must be set together")
        if row["killed_by"] != "-":
            tokens = row["killed_by"].split(",")
            bad = [t for t in tokens if t not in KILLERS]
            if bad or ("none" in tokens and len(tokens) > 1):
                errors.append(f"{row['patch']}: killed_by {row['killed_by']!r} is not in the legend")
            if row["reason"] == "-":
                errors.append(f"{row['patch']}: a measured row needs a reason")
        rows.append(row)
    seen: dict[str, dict] = {}
    for r in rows:
        if r["patch"] in seen:
            errors.append(f"{r['patch']}: two registry rows")
        seen[r["patch"]] = r

    on_disk = []
    for d in DIRS:
        for p in sorted((repo / d).rglob("*")):
            if p.suffix not in (".patch", ".diff") or not p.is_file():
                continue
            rel = str(p.relative_to(repo))
            if p.suffix != ".patch" or p.parent != repo / d:
                errors.append(f"{rel}: a mutant must be a top-level {d}/*.patch")
                continue
            on_disk.append(rel)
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
