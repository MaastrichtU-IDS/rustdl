"""Summarize expired hierarchy walks and optional independent SAT samples."""
import argparse
from collections import Counter
from pathlib import Path
import re
from statistics import median


def summarize(trace, sample):
    data = trace.read_text()
    rows = {}
    for line in data.splitlines():
        if line.startswith("UNVISITED\t"):
            _, iri, rank, kind, width, live = line.split("\t")
            if iri in rows:
                raise ValueError(f"duplicate root {iri}")
            rows[iri] = (int(rank), kind, int(width), int(live))
    total = int(re.search(r"WALK_STOPS unvisited=(\d+)", data)[1])
    if len(rows) != total:
        raise ValueError(f"expected {total} unvisited rows, got {len(rows)}")
    if not rows:
        print("No unvisited roots")
        return
    ranks = sorted(row[0] for row in rows.values())
    finite = [r[3] for r in rows.values() if r[1] == "finite"]
    print("unvisited", total, "rank min/median/max", min(ranks), median(ranks),
          max(ranks), "oracles", dict(Counter(r[1] for r in rows.values())))
    if finite:
        print("finite live median/max", median(finite), max(finite),
              "at most two", sum(n <= 2 for n in finite))
    if not sample:
        return
    n = min(total, 192)
    names = list(rows)
    expected = [names[(2*i+1)*total//(2*n)] for i in range(n)]
    seen = {}
    elapsed = 0
    hits = Counter()
    by_kind = Counter()
    for line in sample.read_text().splitlines():
        if line.startswith("PROFILE\t"):
            _, iri, size, hit, micros = line.split("\t")
            attempts = seen.setdefault(iri, [])
            if (attempts and attempts[-1][1]) or hit not in ("true", "false"):
                raise ValueError(f"invalid probe sequence at {iri}")
            attempts.append((int(size), hit == "true"))
            elapsed += int(micros)
            if hit == "true":
                hits[int(size)] += 1
                by_kind[rows[iri][1]] += 1
    if list(seen) != expected:
        raise ValueError("sample and trace differ")
    for iri, attempts in seen.items():
        sizes = [size for size, _ in attempts]
        if sizes != [4, 6, 10][:len(sizes)] or (len(sizes) < 3 and not attempts[-1][1]):
            raise ValueError(f"missing probes at {iri}")
    print("sample", n, "checked", sum(hits.values()), "first hit", dict(hits),
          "probe seconds", round(elapsed / 1e6, 2))
    for kind, count in sorted(Counter(rows[iri][1] for iri in seen).items()):
        print(kind, "checked", by_kind[kind], "of", count)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("trace", type=Path)
    parser.add_argument("sample", type=Path, nargs="?")
    args = parser.parse_args()
    summarize(args.trace, args.sample)
