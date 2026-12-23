"""Rebuild two required soundness fixtures. See docs/real-ontology-corpus.md."""
import argparse
import hashlib
import subprocess
import tempfile
import xml.etree.ElementTree as ET
import zipfile
from pathlib import Path

EXTERNAL = Path(__file__).resolve().parents[1] / "ontologies" / "external"
ROBOT = "53cd275c8e4c0dad1fc2c1c34174876795cd7d6b6926e1444adcbb0cb3c7ab26"
# The ORE .owl members are already Functional Syntax. Preserve their bytes.
FIXTURES = {
    "alehif-test": (3640, "bdcabced6a8a33718c8df5ec87ebc59f27f00effa8af75c927caf7fbd905f69f"),
    "notgalen": (1016, "496d3db55f2389230de4cd487d012ac99d81af38fdc9879e7c038bacc5a4ccb3"),
}


def verify(path, expected):
    digest = hashlib.sha256(path.read_bytes()).hexdigest()
    if digest != expected:
        raise SystemExit(f"{path}: expected SHA-256 {expected}, got {digest}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="ore2015_sample.zip or pool_sample/files")
    parser.add_argument("robot", type=Path, help="standalone ROBOT 1.9.11 jar")
    parser.add_argument("--output", type=Path, default=EXTERNAL)
    parser.add_argument("--replace", action="store_true", help="replace existing pairs")
    args = parser.parse_args()
    verify(args.robot, ROBOT)
    args.output.mkdir(parents=True, exist_ok=True)
    # Stage both pairs before publishing anything. Never accept a stale oracle
    # after a failed reasoner run or overwrite a different vintage by default.
    with tempfile.TemporaryDirectory(dir=args.output) as tmp:
        staged = []
        for name, (number, digest) in FIXTURES.items():
            src = Path(tmp) / f"{name}.ofn"
            oracle = Path(tmp) / f"{name}-classified.owx"
            if not args.replace:
                for path in (src, oracle):
                    if (args.output / path.name).exists():
                        parser.error(f"{path.name} already exists. Use --replace to regenerate.")
            member = f"ore_ont_{number}.owl"
            if args.source.is_dir():
                src.write_bytes((args.source / member).read_bytes())
            else:
                with zipfile.ZipFile(args.source) as archive:
                    src.write_bytes(archive.read(f"pool_sample/files/{member}"))
            verify(src, digest)
            staged.append((src, oracle))

        for src, oracle in staged:
            print(f"{src.name}: classifying with ROBOT 1.9.11 / HermiT", flush=True)
            subprocess.run([
                "java", "-Xmx8g", "-jar", str(args.robot), "reason",
                "--reasoner", "hermit", "--axiom-generators", "subclass EquivalentClass",
                "--input", str(src), "--output", str(oracle),
            ], check=True)
            if ET.parse(oracle).getroot().find("{http://www.w3.org/2002/07/owl#}SubClassOf") is None:
                raise SystemExit(f"Missing OWL/XML subclass hierarchy in {oracle}")

        for pair in staged:
            for path in pair:
                path.replace(args.output / path.name)


if __name__ == "__main__":
    main()
