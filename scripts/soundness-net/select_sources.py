#!/usr/bin/env python3
"""Select the soundness net's fixtures and write `sources.json` for export.py (#363).

Local only: it reads the #363 generated-net sweeps (records, case bodies, oracle caches) and
the canary directories. Paths come from a config file (`--config`, JSON), so the selection
can be reproduced on another host:

    {"sweeps": [{"name": "363u", "root": "...", "tag": "control3", "n": 90}, ...],
     "adjudicated": [{"name": "363n", "root": "...", "records": ["out/control", "out/main-ifp"],
                      "cases": ["case-00001", ...], "proof": "..."}],
     "canaries": [{"prefix": "c708", "dir": "...", "cache": "...", "aug": "...",
                   "files": [...], "hand": {"name": "proof"}}],
     "inplace": [{"prefix": "laws", "glob": "crates/owl-dl-cli/tests/fixtures/laws/*.ofn",
                  "cache": "..."}],
     "real": [{"id": "r-pizza", "src": "real/pizza.owl", "raw": "...", "ofn": "...",
               "cache": "...", "surfaces": [...], "queries": [10, 40], "peer_input": "ofn"}],
     "profile": [{"id": "p-...", "file": "...", "expect": {...}, "why": "...", "origin": "..."}]}

Tier G (tier H for a sweep with `"tier": "H"`: a single-oracle profile, scripts/gen/oracle.py
`hermit-only`), per sweep: every record whose peers agree (`oracle.verdict == "agree"`) with no spec
override, label conflict or spec finding. From those it takes every former `finding`, then
round-robins over (motif shape, polarity) groups with a seeded RNG up to `n`.

Two per-sweep options (#741 review), for profiles whose records carry no `polarity`:
  "polarity_from_motif": true   the polarity is the motif's `ent`/`ctl` component, so the
                                round-robin balances entailed cases against their controls.
  "include_shapes": [shape...]  every eligible record of these motif shapes is taken (before
                                the round-robin; they count towards `n`).
"""
import argparse
import json
import random
import sys
from collections import defaultdict
from pathlib import Path


def eligible(r):
    return (r["oracle"].get("verdict") == "agree" and not r.get("spec_overridden")
            and not r.get("label_conflict") and not r.get("spec_findings"))


def select_sweep(sw, seed):
    root = Path(sw["root"])
    recs = [json.loads(p.read_text()) for p in sorted((root / "out" / sw["tag"] / "cases")
                                                      .glob("*.json"))]
    pool = [r for r in recs if eligible(r)]
    shape = lambda r: (r.get("motif") or "none").split("/")[0]  # noqa: E731
    include = set(sw.get("include_shapes", []))
    chosen = [r for r in pool if r["bucket"] == "finding" or shape(r) in include]
    rest = [r for r in pool if r not in chosen]
    groups = defaultdict(list)
    for r in rest:
        pol = r.get("polarity") or "-"
        if sw.get("polarity_from_motif"):
            last = (r.get("motif") or "").split("/")[-1]
            pol = last if last in ("ent", "ctl") else pol
        groups[(shape(r), pol)].append(r)
    rng = random.Random(f"{seed}:{sw['name']}")
    for g in groups.values():
        rng.shuffle(g)
    keys = sorted(groups)
    while len(chosen) < sw["n"] and any(groups[k] for k in keys):
        for k in keys:
            if groups[k] and len(chosen) < sw["n"]:
                chosen.append(groups[k].pop())
    out = []
    for r in sorted(chosen, key=lambda r: r["case"]):
        tier = sw.get("tier", "G")
        out.append({"tier": tier, "id": f"{tier.lower()}{sw['name']}-{r['case']}",
                    "file": str(root / "cases" / f"{r['case']}.ofn"),
                    "cache": str(root / "ocache"), "aug": str(root / "out" / "augmented"),
                    "origin": f"{sw['name']} {sw['tag']} {r['case']} bucket={r['bucket']} "
                              f"motif={r.get('motif')}"})
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--config", required=True)
    ap.add_argument("--out", required=True)
    ap.add_argument("--seed", type=int, default=20261211)
    a = ap.parse_args()
    cfg = json.loads(Path(a.config).read_text())
    out = []
    for sw in cfg.get("sweeps", []):
        out += select_sweep(sw, a.seed)
    for adj in cfg.get("adjudicated", []):
        root = Path(adj["root"])
        for c in adj["cases"]:
            out.append({"tier": "A", "id": f"a{adj['name']}-{c}",
                        "file": str(root / "cases" / f"{c}.ofn"), "cache": str(root / "ocache"),
                        "aug": str(root / "out" / "augmented"), "proof": adj["proof"],
                        "surfaces": ["classify", "perpair", "consistent", "realize"],
                        "origin": f"{adj['name']} {c} (peer-disagree, adjudicated by hand)"})
    for can in cfg.get("canaries", []):
        for f in can["files"]:
            name = Path(f).stem
            hand = can.get("hand", {})
            src = {"tier": "A" if name in hand else "C", "id": f"{can['prefix']}-{name}",
                   "file": str(Path(can["dir"]) / f), "cache": can["cache"], "aug": can["aug"],
                   "surfaces": ["classify", "perpair", "consistent", "realize"],
                   "origin": f"{can['prefix']} canary {f}"}
            if name in hand:
                src["proof"] = hand[name]
            out.append(src)
    for ip in cfg.get("inplace", []):
        repo = Path(__file__).resolve().parents[2]
        for f in sorted(repo.glob(ip["glob"])):
            out.append({"tier": "C", "id": f"{ip['prefix']}-{f.stem}", "file": str(f),
                        "inplace": True, "cache": ip["cache"], "realize": False,
                        "surfaces": ["classify", "consistent"],
                        "origin": str(f.relative_to(repo))})
    out += [dict(r, tier="R") for r in cfg.get("real", [])]
    out += [dict(r, tier="P") for r in cfg.get("profile", [])]
    Path(a.out).write_text(json.dumps(out, indent=1) + "\n")
    tiers = defaultdict(int)
    for s in out:
        tiers[s["tier"]] += 1
    print(f"wrote {len(out)} sources: {dict(tiers)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
