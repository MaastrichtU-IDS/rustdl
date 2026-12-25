"""Measure checked exclusions over a fixed ORE manifest in two walk traces."""
import argparse
from pathlib import Path


def manifest(ontology, residual=False, gaps=False):
    def iri(name):
        return name.replace("obo:", "http://purl.obolibrary.org/obo/", 1)

    pairs = set()
    suffix = ".gaps.tsv" if gaps else ".residual.tsv" if residual else ".tsv"
    for line in Path(__file__).with_name(ontology + suffix).read_text().splitlines():
        root, *targets = line.split("\t")[0 if residual or gaps else 2:]
        pairs.update((iri(root), iri(target)) for target in targets)
    return pairs


def checked(path, pairs, evidence=False):
    targets = {}
    if evidence:
        for root, target in pairs:
            targets.setdefault(root, set()).add(target)
    hits = set()
    rows = 0
    with path.open() as trace:
        for line in trace:
            if line.startswith("LOCAL\t"):
                _, root, target = line.rstrip("\n").split("\t")
                if (root, target) in pairs:
                    hits.add((root, target))
            elif evidence and line.startswith("FINITE_ROW\t"):
                _, root, *labels, end = line.rstrip("\n").split("\t")
                if end != "END" or root not in labels:
                    raise ValueError(f"Incomplete row for {root}")
                if any(not (name.startswith("<") and name.endswith(">")) for name in labels):
                    raise ValueError(f"Malformed label for {root}")
                rows += 1
                root = root[1:-1]
                if root in targets:
                    present = {name[1:-1] for name in labels}
                    hits.update((root, t) for t in targets[root] - present)
    if evidence and not rows:
        raise ValueError(f"No FINITE_ROW records in {path}")
    return hits


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ontology", choices=["11196", "11553"])
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--evidence", action="store_true", help="include verified cache rows")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--gaps", action="store_true", help="use the fixed 154-pair subset")
    group.add_argument("--residual", action="store_true", help="use the fixed 622-pair subset")
    args = parser.parse_args()
    pairs = manifest(args.ontology, args.residual, args.gaps)
    old = checked(args.before, pairs, args.evidence)
    new = checked(args.after, pairs, args.evidence)
    print(f"{args.ontology} pairs={len(pairs)} before={len(old)} after={len(new)} "
          f"gained={len(new - old)} lost={len(old - new)}")
