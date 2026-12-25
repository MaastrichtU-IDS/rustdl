"""Measure checked local exclusions over a fixed ORE manifest in two walk traces."""
import argparse
from pathlib import Path


def manifest(ontology, residual=False):
    def iri(name):
        return name.replace("obo:", "http://purl.obolibrary.org/obo/", 1)

    pairs = set()
    suffix = ".residual.tsv" if residual else ".tsv"
    for line in Path(__file__).with_name(ontology + suffix).read_text().splitlines():
        root, *targets = line.split("\t")[0 if residual else 2:]
        pairs.update((iri(root), iri(target)) for target in targets)
    return pairs


def checked(path, pairs):
    hits = set()
    with path.open() as trace:
        for line in trace:
            if line.startswith("LOCAL\t"):
                _, root, target = line.rstrip("\n").split("\t")
                if (root, target) in pairs:
                    hits.add((root, target))
    return hits


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ontology", choices=["11196", "11553"])
    parser.add_argument("before", type=Path)
    parser.add_argument("after", type=Path)
    parser.add_argument("--residual", action="store_true", help="use the fixed 622-pair subset")
    args = parser.parse_args()
    pairs = manifest(args.ontology, args.residual)
    old = checked(args.before, pairs)
    new = checked(args.after, pairs)
    print(f"{args.ontology} pairs={len(pairs)} before={len(old)} after={len(new)} "
          f"gained={len(new - old)} lost={len(old - new)}")
