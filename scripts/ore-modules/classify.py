"""Bound classification time and retry with equivalent axiom orders."""
import os
import random
import subprocess
import sys
import tempfile
from pathlib import Path


def classify(file, classpath):
    cmd = ["java", "-Xmx1500m", "-XX:ActiveProcessorCount=2", "-cp", classpath, "ClassifyModule"]
    lines = file.read_text().splitlines()
    if lines[0] != "Ontology(" or lines[-1] != ")":
        raise ValueError("Expected one axiom per line from ModuleAudit extract")
    with tempfile.TemporaryDirectory() as work:
        for seed, seconds in [(None, 30), (1, 30), (3, 30), (None, 300)]:
            path = file
            if seed is not None:
                axioms = lines[1:-1]
                random.Random(seed).shuffle(axioms)
                path = Path(work) / "retry.ofn"
                path.write_text("Ontology(\n" + "\n".join(axioms) + "\n)\n")
            try:
                attempt = cmd if seconds == 30 else ["java", "-Xmx2g", *cmd[3:]]
                result = subprocess.run(attempt + [str(path)], timeout=seconds, stdout=subprocess.PIPE)
            except subprocess.TimeoutExpired:
                continue
            if result.returncode == 0:
                sys.stdout.buffer.write(result.stdout)
                return
    raise RuntimeError(f"No complete classification for {file}")


if __name__ == "__main__":
    classify(Path(sys.argv[1]), os.pathsep.join([sys.argv[2], os.environ["ROBOT_JAR"]]))
