"""Reproduce the 36 #754 ladders and seven controls. Run from repository root."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile

FIXTURES = Path("crates/owl-dl-cli/tests/fixtures")


def cases(directory):
    for name in ("vA_min", "vB_inv", "late1_enc", "advR"):
        source = (FIXTURES / "wedge_refire" / f"{name}.ofn").read_text()
        role = "ObjectInverseOf(:r)" if name == "vB_inv" else ":r"
        iri = role.replace(":r", "<http://ex/#r>")
        demand = f"SubClassOf(<http://ex/#U0> ObjectSomeValuesFrom({iri} <http://ex/#W>))"
        assert source.count(demand) == 1
        for n in range(1, 10):
            axioms = ["Declaration(ObjectProperty(:k))", "Declaration(Class(:Late2))"]
            for i in range(n):
                axioms.append(f"Declaration(Class(:K{i})) Declaration(Class(:T{i}))")
            axioms.append("SubClassOf(:U0 ObjectSomeValuesFrom(:k :K0))")
            for i in range(n - 1):
                axioms.append(f"SubClassOf(:K{i} ObjectSomeValuesFrom(:k :K{i+1}))")
            axioms.append(f"SubClassOf(:K{n-1} ObjectAllValuesFrom(ObjectInverseOf(:k) :T{n-1}))")
            for i in range(n - 1, 0, -1):
                axioms.append(f"SubClassOf(:T{i} ObjectAllValuesFrom(ObjectInverseOf(:k) :T{i-1}))")
            axioms.extend(["SubClassOf(:T0 :Late2)", f"SubClassOf(:Late2 ObjectSomeValuesFrom({role} :W))"])
            path = directory / f"{name}{n}.ofn"
            path.write_text("Prefix(:=<http://ex/#>)\n" + source.replace(demand, "\n".join(axioms)))
            yield path
    yield from sorted((FIXTURES / "wedge_refire").glob("*.ofn"))
    for name in ("late1", "late1_ctl"):
        yield FIXTURES / "nonsimple_tableau" / f"{name}.ofn"


def rewrites(directory):
    """Four bases × five depths × eight positive/negative return pairs."""
    rung = "SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))"
    returns = {
        "child": "SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) :T1))",
        "choice": "DisjointClasses(:K0 :Z) SubClassOf(:T2 ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
        "unique": "SubClassOf(:T2 ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:k) :T1) ObjectMaxCardinality(1 ObjectInverseOf(:k))))",
        "parent": "SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) :T1)",
        "n2b": "DisjointClasses(:K0 :Z) SubClassOf(ObjectSomeValuesFrom(:k :T2) ObjectUnionOf(:T1 :Z))",
        "n2": "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:K0 ObjectSomeValuesFrom(:k :T2)) ObjectUnionOf(:T1 :Z))",
        "n1": "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:T2 :K1) ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
        "n1b": "DisjointClasses(:K0 :Z) SubClassOf(ObjectIntersectionOf(:K1 :T2) ObjectAllValuesFrom(ObjectInverseOf(:k) ObjectUnionOf(:T1 :Z)))",
    }
    controls = {
        "child": returns["child"].replace(":K1", ":Z"),
        **{key: returns[key].replace("DisjointClasses(:K0 :Z) ", "")
           for key in ("choice", "n1", "n1b", "n2", "n2b")},
        "unique": returns["unique"].replace("Cardinality(1", "Cardinality(2"),
        "parent": returns["parent"].replace(":K0", ":Z"),
    }
    for path in cases(directory):
        if path.parent != directory or path.stem[-1] not in "45678":
            continue
        source = path.read_text()
        assert source.count(rung) == 1
        for suffix, variants in [("", returns), ("_ctl", controls)]:
            for key, expr in variants.items():
                target = directory / f"{path.stem}_{key}{suffix}.ofn"
                target.write_text(source.replace(rung, "Declaration(Class(:Z)) " + expr))
                yield target


def compare(args, path):
    output = subprocess.check_output(
        ["java", "-cp", args.robot, "org.semanticweb.HermiT.cli.CommandLine", "-U", path.resolve()],
        text=True, timeout=30,
    ).splitlines()
    assert "owl:Nothing" in output[1]
    expected = sorted(re.split("[:#]", x.strip().rstrip(">"))[-1] for x in output[2:] if x.strip())
    assert expected == ([] if path.stem.endswith("_ctl") else ["G2", "P", "PM", "Q", "X"])
    for refire in ("0", "1"):
        for arm in ("base", "default", "off", "on", "validate", "scan"):
            env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}
            env["RUSTDL_WEDGE_REFIRE_ALL"] = refire
            # The guard is on by default, so "base" and "off" turn it off explicitly.
            if arm != "default":
                env["RUSTDL_WEDGE_EQUAL_PARENT_LABELS"] = "0" if arm in ("base", "off") else "1"
            if arm == "scan":
                env.update(RUSTDL_WEDGE_BLOCK_WITNESS="0", RUSTDL_WEDGE_BLOCK_MEMO="0")
            if arm == "validate":
                env["RUSTDL_WEDGE_BLOCK_VALIDATE"] = "1"
            binary = args.base if arm == "base" else args.head
            try:
                result = json.loads(subprocess.check_output(
                    [binary, "classify", "--json", "--pair-timeout-ms", "1000", path],
                    env=env, timeout=3,
                ))
            except subprocess.TimeoutExpired:
                if arm in ("base", "off"):
                    raise
                print(path.stem, refire, arm, "timeout")
                raise
            if arm == "base":
                base = result
            if arm == "off":
                assert result == base, (path, arm, refire)
            if arm == "validate":
                check = result["wedge_block_validation"]
                print(path.stem, refire, "exits", check["sat_exits"], check["validated"], check["invalid"])
            actual = sorted(x.split("#")[-1] for x in result["unsatisfiable"])
            matched = result["consistent"] and actual == expected
            print(path.stem, refire, arm, "match" if matched else "miss")
            if arm in ("default", "on", "validate", "scan") and not matched:
                raise SystemExit(f"{path.stem} refire={refire} {arm}: expected {expected}, got {actual}, consistent={result['consistent']}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("base", "head", "robot"):
        parser.add_argument(arg)
    parser.add_argument("--rewrites", action="store_true", help="run the 320 return variants instead")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for fixture in (rewrites if args.rewrites else cases)(Path(tmp)):
            compare(args, fixture)
