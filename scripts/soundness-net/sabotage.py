#!/usr/bin/env python3
"""Sabotage the soundness-net gate, one rule at a time, and check its self-test notices (#363).

Each entry loosens one rule in a copy of check.py. The self-test (`check.py --self-test`) must
then fail. A sabotage it survives is a rule nothing pins: add a scenario. Run after changing
check.py; it takes a few minutes (each self-test waits out a scripted hang).

Usage: sabotage.py [--jobs 4]
"""
import argparse
import shutil
import subprocess
import sys
import tempfile
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent

# name: (text in check.py, replacement). Each text must occur exactly once.
SABOTAGES = {
    "an unsignalled miss read as signalled": (
        'r.add(surface, i, "MISS-signalled" if sig else "MISS-unsignalled",',
        'r.add(surface, i, "MISS-signalled",'),
    "the ratchet off (any signalled miss passes)": (
        '            elif ref == "freeze" and outcome == "MISS-signalled":',
        '            elif outcome == "MISS-signalled":'),
    "a `freeze` row covers an FP": (
        '            elif ref == "freeze" and outcome == "MISS-signalled":',
        '            elif ref == "freeze":'),
    "no stale-row check": (
        "            if key[0] in selected and key not in seen:\n                msg",
        "            if False:\n                msg"),
    "a stale `#N` row fails": (
        '(warns if ref.startswith("#") else fails).append(msg)', "fails.append(msg)"),
    "a stale `freeze` row only warns": (
        '(warns if ref.startswith("#") else fails).append(msg)', "warns.append(msg)"),
    "no de-certification": (
        'if case.get("certified") and not defaults and not j["completeness_guaranteed"]:',
        "if False:"),
    "no sha check": ('    if sha != case["sha256"]:', "    if False:"),
    "no elision": ('def implied(item, items):\n    """',
                   'def implied(item, items):\n    return False\n    """'),
    "`te` scored on classify": (
        '    cls_excluded = excluded | {i for i in truth if i.startswith("te|")}',
        "    cls_excluded = excluded"),
    "lax JSON keys": ("    v = j[field]", "    v = j.get(field, False)"),
    "defaults mode reports misses": (
        "        if defaults:\n            return\n        for i in miss:",
        "        for i in miss:"),
    "a timeout is not an error": (
        '        r.add(surface, "-", "error", f"timeout after {limit}s (hang)")\n'
        "            return None, None",
        "        return None, None"),
    "realize ignores types": (
        "                            mine |= {f\"type|{ind['iri']}|{c}\" for c in ind[\"types\"]\n"
        "                                     if c in classes}",
        "                            pass"),
    "exit 3 is an error": ("ok_rcs=(0, 3)):", "ok_rcs=(0,)):"),
    "a HANG row covers any error": (
        'if detail.startswith("timeout") and ref and ref.startswith("#"):',
        'if ref and ref.startswith("#"):'),
    "HANG rows ignored": (
        'if detail.startswith("timeout") and ref and ref.startswith("#"):', "if False:"),
    "tier P checks nothing": (
        '    for surface, want in sorted(case["expect"].items()):',
        '    for surface, want in []:'),
    "tier P ignores the field value": (
        "            if not ok:\n                r.add(surface, field,",
        "            if False:\n                r.add(surface, field,"),
    "tier P ignores an inconsistent exit": (
        '        if j == "inconsistent":  # an error exit, no JSON, so no signal\n'
        '            r.add(surface, "KB", "MISS-unsignalled",',
        '        if j == "inconsistent":  # an error exit, no JSON, so no signal\n'
        '            continue\n            r.add(surface, "KB", "MISS-unsignalled",'),
    "classify ignores an inconsistent exit": (
        '            if j == "inconsistent":\n                gate("classify"',
        '            if False:\n                gate("classify"'),
    "consistent ignores an inconsistent exit": (
        '            if j == "inconsistent":\n                gate("consistent"',
        '            if False:\n                gate("consistent"'),
    "prophier ignores an inconsistent exit": (
        '                gate("prophier", "prophier", {}, {"KB"}, {"KB"} & truth, signal_list=[])',
        "                pass"),
    "prophier scores nothing": (
        '                gate("prophier", "prophier", j, set(), {"KB"} & truth)',
        "                pass"),
    "perpair checks nothing": (
        "                for i in fp:\n                    r.add(\"perpair\", i, \"FP\")",
        "                pass"),
    "realize ignores an inconsistent exit": (
        '                gate("realize", "realize", {}, {"KB"}, {"KB"} & truth, signal_list=[])',
        "                pass"),
    "a query ignores an inconsistent exit": (
        '                if j == "inconsistent":\n                    r.add(surface, "KB", "FP")\n'
        "                elif isinstance(j, dict):\n"
        '                    gate(surface, "query", j, {item} if j["entailed"]',
        '                if False:\n                    pass\n'
        "                elif isinstance(j, dict):\n"
        '                    gate(surface, "query", j, {item} if j["entailed"]'),
    "`excluded` ignored": (
        "        fp, miss = compare(mine, truth_, excluded if excl is None else excl)",
        "        fp, miss = compare(mine, truth_, set())"),
    "realize KB-only check dropped": (
        '                else:\n                    want = {"KB"} & truth',
        "                else:\n                    want = set()"),
    "an unknown --only id is ignored": (
        "        if unknown:\n            raise SystemExit", "        if False:\n            raise SystemExit"),
    "orphan known rows are ignored": (
        "    if orphans:\n        raise SystemExit", "    if False:\n        raise SystemExit"),
    "the options do not reach the call": (
        "        off = {} if early else EARLY_OFF", "        off = {}"),
    "only one of the options is set": (
        'EARLY_OFF = {"RUSTDL_SHARED_MODEL": "0", "RUSTDL_SAT_INVERSE": "0", "RUSTDL_UNREAD_ROLES": "0"}',
        'EARLY_OFF = {"RUSTDL_SHARED_MODEL": "0"}'),
    "the option for unread existentials is not set": (
        '"RUSTDL_SAT_INVERSE": "0", "RUSTDL_UNREAD_ROLES": "0"}', '"RUSTDL_SAT_INVERSE": "0"}'),
    "the run is not checked for the options": (
        "            if (key in j) != (key in due):", "            if False:"),
    "only the run with the options off is checked": (
        "            if (key in j) != (key in due):", "            if key in j and key not in due:"),
    "queries are not checked for the options": (
        "            if (key in j) != (key in due):",
        "            if args[0] in EARLY_IN and (key in j) != (key in due):"),
    "own limits are ignored": (
        'OWN_TIMEOUT.get((case["id"], surface), CALL_TIMEOUT)', "CALL_TIMEOUT"),
    "known rows written with the early answers off": (
        'a.mode != "full" or not early):', 'a.mode != "full"):'),
    "an empty fixture set passes": (
        "    if not cases:\n        raise SystemExit", "    if False:\n        raise SystemExit"),
}


def run_one(name, old, new, src):
    if src.count(old) != 1:
        return name, f"PATTERN ({src.count(old)} matches): update this sabotage"
    with tempfile.TemporaryDirectory(prefix="net-sabotage-") as d:
        dst = Path(d) / "scripts" / "soundness-net"
        dst.mkdir(parents=True)
        shutil.copy(HERE.parent / "owl_readers.py", dst.parent)
        (dst / "check.py").write_text(src.replace(old, new))
        p = subprocess.run([sys.executable, str(dst / "check.py"), "--self-test"],
                           capture_output=True, text=True, timeout=900)
        named = [line[5:].split(":")[0] for line in p.stdout.splitlines()
                 if line.startswith("FAIL")]
        return name, (f"caught by {', '.join(named)}" if p.returncode else "MISSED")


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--jobs", type=int, default=4)
    a = ap.parse_args()
    src = (HERE / "check.py").read_text()
    with ThreadPoolExecutor(max_workers=a.jobs) as ex:
        out = list(ex.map(lambda kv: run_one(kv[0], *kv[1], src), SABOTAGES.items()))
    bad = 0
    for name, verdict in out:
        bad += not verdict.startswith("caught")
        print(f"{'ok  ' if verdict.startswith('caught') else 'FAIL'} {name}: {verdict}")
    print(f"{len(out)} sabotages, {bad} not caught")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
