"""Generate deterministic snapshots for an ORE replay from flat, line-oriented OFN."""
import argparse
from pathlib import Path
import re

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("base", type=Path)
parser.add_argument("output", type=Path)
args = parser.parse_args()
source = args.base.read_text(encoding="utf-8").rstrip()
if "urn:bench777:" in source or not source.endswith(")"):
    parser.error("input must end in ')' and not use the test namespace")
classes = sorted(set(re.findall(r"^Declaration\(Class\((<[^>]+>)\)\)\s*$", source, re.M)))
if len(classes) < 2:
    parser.error("need at least two unannotated full-IRI class declarations on separate lines")
a, b = classes[:2]
x, y, r, s = [f"<urn:bench777:{k}>" for k in "XYrs"]
decl = [f"Declaration(Class({x}))", f"Declaration(Class({y}))"]
edge = f"SubClassOf({x} {a})"
roles = [f"Declaration(ObjectProperty({v}))" for v in [r, s]]
roles += [f"SubClassOf({x} ObjectSomeValuesFrom({r} {a}))",
          f"SubClassOf(ObjectSomeValuesFrom({s} {a}) {y})"]
snapshots = {
    "00-base": [],
    "01-names": decl,
    "02-add": decl + [edge],
    "03-mixed": decl + [f"SubClassOf({x} {b})"],
    "04-unsat": decl + [edge, f"DisjointClasses({x} {a})"],
    "05-role": decl + roles,
    "06-include": decl + roles + [f"SubObjectPropertyOf({r} {s})"],
    "07-retract": decl + roles,
    "08-retire": [],
}
args.output.mkdir(parents=True, exist_ok=False)
for label, axioms in snapshots.items():
    text = source[:-1] + "\n" + "\n".join(axioms) + "\n)" if axioms else source
    (args.output / (label + ".ofn")).write_text(text + "\n", encoding="utf-8")
