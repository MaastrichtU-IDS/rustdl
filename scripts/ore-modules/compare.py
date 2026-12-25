"""Compare complete HermiT results on subsets to one full RustDL JSON hierarchy."""
import argparse
import collections
import json
from pathlib import Path


def hierarchy(data):
    edges = collections.defaultdict(set)
    for a, b in data["direct_subsumptions"]:
        edges[a].add(b)
    for group in data["equivalent_groups"]:
        for a in group:
            edges[a].update(group)
    result = set()
    for a in list(edges):
        seen, todo = {a}, list(edges[a])
        while todo:
            b = todo.pop()
            if b not in seen:
                seen.add(b)
                result.add((a, b))
                todo.extend(edges.get(b, ()))
    return result


def compare(ontology, rust, directory):
    data = json.loads(rust.read_text())
    known = hierarchy(data)
    empty = set(data["unsatisfiable"])
    seeds = Path(__file__).with_name(ontology + ".tsv").read_text().splitlines()
    labels, bottoms = set(), set()
    for j, line in enumerate(seeds):
        kind = line.split("\t")[0]
        path = directory / f"{j}.{kind}.tsv"
        # Only successful Java processes should have a published result.
        for pair in path.read_text().splitlines():
            a, b = pair.split("\t")
            if b == "-":
                bottoms.add(a)
            else:
                labels.add((a, b))
    print(ontology, len(seeds), "modules,", len(labels), "links,", len(bottoms), "empty")
    for a in sorted(bottoms - empty):
        print(a, "-", sep="\t")
    for a, b in sorted(labels - known):
        if a not in empty and a not in bottoms:
            print(a, b, sep="\t")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ontology", choices=["11196", "11553"])
    parser.add_argument("rust", type=Path)
    parser.add_argument("directory", type=Path)
    compare(**vars(parser.parse_args()))
