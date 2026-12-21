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


def compare(args, path):
    output = subprocess.check_output(
        ["java", "-cp", args.robot, "org.semanticweb.HermiT.cli.CommandLine", "-U", path.resolve()],
        text=True, timeout=30,
    ).splitlines()
    assert "owl:Nothing" in output[1]
    expected = sorted(re.split("[:#]", x.strip().rstrip(">"))[-1] for x in output[2:] if x.strip())
    assert expected == ([] if path.stem == "late1_ctl" else ["G2", "P", "PM", "Q", "X"])
    for refire in ("0", "1"):
        for arm in ("base", "default", "off", "on", "validate", "scan"):
            env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}
            env["RUSTDL_WEDGE_REFIRE_ALL"] = refire
            if arm not in ("base", "default"):
                env["RUSTDL_WEDGE_EQUAL_PARENT_LABELS"] = "0" if arm == "off" else "1"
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
                if arm in ("base", "default", "off"):
                    raise
                print(path.stem, refire, arm, "timeout")
                continue
            if arm == "base":
                base = result
            if arm in ("default", "off"):
                assert result == base, (path, arm, refire)
            if arm == "validate":
                check = result["wedge_block_validation"]
                print(path.stem, refire, "exits", check["sat_exits"], check["validated"], check["invalid"])
            actual = sorted(x.split("#")[-1] for x in result["unsatisfiable"])
            print(path.stem, refire, arm, "match" if result["consistent"] and actual == expected else "miss")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("base", "head", "robot"):
        parser.add_argument(arg)
    args = parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        for fixture in cases(Path(tmp)):
            compare(args, fixture)
