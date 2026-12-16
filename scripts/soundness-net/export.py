#!/usr/bin/env python3
"""Build the soundness net's fixtures from oracle-checked sources (#363). Run locally only.

This needs the peers' cached answers (scripts/gen/oracle.py caches); it never runs a peer itself,
except through `--refresh-oracle`. It writes:

    tests/soundness-net/cases/<id>.ofn   committed inputs (tiers A and G)
    tests/soundness-net/expected.jsonl   one row per fixture (all tiers)

and it reads a source list, `sources.json`, of entries:

    {"tier": "G", "id": "...", "file": "<.ofn>", "cache": "<oracle cache>", "aug": "<aug dir>",
     "realize": true}
    {"tier": "C", ...}             a canary: as G, peers agree (`"inplace": true` keeps the file
                                   where it is in the repo instead of copying it)
    {"tier": "A", ..., "proof": "<where the hand proof is>"}
    {"tier": "H", ...}             as G, from a single-oracle profile (`oracle_policy:
                                   hermit-only`, scripts/gen/oracle.py): HermiT alone
    {"tier": "P", "id": "...", "file": "<.ofn>", "expect": {surface: {field: value}}}
                                   outside OWL 2 DL, so no oracle: rustdl must finish and say so
    {"tier": "R", "id": "r-pizza", "src": "real/pizza.owl", "raw": "<fetched file>",
     "ofn": "<ROBOT conversion the peers read>", "cache": "...", "surfaces": [...]}

The oracle policy (MANIFEST.md):
- G and C: Konclude and HermiT agree on the whole answer (`oracle.agree`).
- A: the peers disagree, a hand proof exists and HermiT's answer is adopted. The proof is cited
  in `provenance`.
- H: HermiT alone, for a profile Konclude cannot read (string facets, #722 PR4). The
  single-oracle caveat is in `provenance` and in the row's `oracle_policy`.
- R: per item, an item both peers give holds; an item one peer gives is `excluded` (neither
  scored as holding nor as denied); a consistency disagreement drops the ontology.

Queries are chosen with a seeded RNG per fixture, balanced between oracle positives and
negatives.

Usage: export.py --sources sources.json --dest tests/soundness-net [--seed 20261211] [--append]

`--append` adds the sources' rows to the existing `expected.jsonl` and leaves every existing
row byte-identical (a new id only; a repeated id is an error). Use it to add a tier without
the original sweeps' oracle caches.
"""
import argparse
import hashlib
import json
import random
import shutil
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts" / "gen"))
sys.path.insert(0, str(REPO / "scripts"))
import oracle as orc  # noqa: E402
import run as gen_run  # noqa: E402
from owl_readers import THING  # noqa: E402


def sha_file(p):
    return hashlib.sha256(Path(p).read_bytes()).hexdigest()


def hermit_answer(peer):
    if peer.get("status") != "ok":
        return None
    if not peer["consistent"]:
        return {"consistent": False}
    excl = set(peer["unsat"]) | set(peer["thing_equiv"])
    return {"consistent": True, "unsat": peer["unsat"], "thing_equiv": peer["thing_equiv"],
            "pairs": sorted([s, t] for s, t in orc.pairs_excluding(peer, excl))}


def per_item(k, h):
    """(answer, excluded items) from two consistent-agreeing peers, item by item."""
    def items(p):
        excl = set(p["unsat"]) | set(p["thing_equiv"])
        return ({f"unsat|{c}" for c in p["unsat"]} | {f"te|{c}" for c in p["thing_equiv"]}
                | {f"pair|{s}|{t}" for s, t in orc.pairs_excluding(p, excl)})
    ki, hi = items(k), items(h)
    both = ki & hi
    ans = {"consistent": True,
           "unsat": sorted(i.split("|")[1] for i in both if i.startswith("unsat|")),
           "thing_equiv": sorted(i.split("|")[1] for i in both if i.startswith("te|")),
           "pairs": sorted(i.split("|")[1:] for i in both if i.startswith("pair|"))}
    return ans, sorted(ki ^ hi)


def raw_peers(raw, classes, cache_dir):
    """Both peers on the exact pinned bytes (not a conversion: ROBOT's OFN made Konclude drop
    classes on ro). Cached per raw sha256."""
    key = sha_file(raw)
    cache = Path(cache_dir) / f"raw-{key}.json"
    if cache.exists():
        rec = json.loads(cache.read_text())
        if rec.get("version") == 2:
            return rec["konclude"], rec["hermit"], set(rec["unscored"])
    import tempfile
    from owl_readers import owx_declared_classes
    unscored = set()
    with tempfile.TemporaryDirectory(prefix="net-oracle-") as work:
        k = orc.konclude(Path(raw), classes, work)
        if k.get("why") == "hierarchy omits declared classes":
            # Konclude lists only classes declared in the RDF it read; ROBOT also declares
            # classes the file merely references (wine names two food classes). Score the
            # classes both see; the rest are recorded as unscored, never as denied.
            seen = owx_declared_classes(Path(work) / "kon.owx")
            unscored = classes - seen
            if len(unscored) > max(2, len(classes) // 50):
                raise SystemExit(f"{raw}: Konclude omits {len(unscored)} classes: not a "
                                 "declaration gap, a failure")
            classes = classes - unscored
            k = orc.konclude(Path(raw), classes, work)
        h = orc.hermit(Path(raw), classes, work)
    Path(cache_dir).mkdir(parents=True, exist_ok=True)
    cache.write_text(json.dumps({"version": 2, "sha256": key, "konclude": k, "hermit": h,
                                 "unscored": sorted(unscored)}))
    return k, h, unscored


def pick_queries(rng, ans, classes, n_sat=1, n_sub=1):
    """Balanced, seeded per-query checks on a consistent oracle answer."""
    if not ans["consistent"] or not classes:
        return []
    cl = sorted(classes)
    unsat = sorted(set(ans["unsat"]) & classes)
    sat = sorted(set(cl) - set(unsat))
    held = sorted(tuple(p) for p in ans["pairs"])
    te = set(ans["thing_equiv"])
    out = []
    for i in range(n_sat):
        pool = unsat if (i % 2 == 0 and unsat) else sat
        if pool:
            c = rng.choice(pool)
            out.append({"q": "sat", "c": c, "unsat": c in unsat})
    for i in range(n_sub):
        if i % 2 == 0 and held:
            s, t = rng.choice(held)
            out.append({"q": "sub", "sub": s, "sup": t, "holds": True})
        else:
            for _ in range(50):
                s, t = rng.choice(cl), rng.choice(cl)
                if (s != t and (s, t) not in set(held) and s not in unsat and t not in te):
                    out.append({"q": "sub", "sub": s, "sup": t, "holds": False})
                    break
    for c in sorted(te & classes):
        # `te|C` is not scored on classify (check.py), so every C ≡ ⊤ gets its own query.
        out.append({"q": "sub", "sub": THING, "sup": c, "holds": True})
    seen, uniq = set(), []
    for q in out:
        k = json.dumps(q, sort_keys=True)
        if k not in seen:
            seen.add(k)
            uniq.append(q)
    return uniq


def row_for(src, dest_cases, rng):
    tier = src["tier"]
    if tier == "P":
        dest = dest_cases / f"{src['id']}.ofn"
        shutil.copyfile(src["file"], dest)
        return {"id": src["id"], "tier": "P", "src": str(dest.relative_to(REPO)),
                "sha256": sha_file(dest), "provenance": src["why"], "classes": [],
                "oracle": None, "excluded": [], "types": None,
                "surfaces": sorted(src["expect"]), "expect": src["expect"],
                "origin": src.get("origin", src["file"]), "queries": []}
    if tier in ("G", "C", "A", "H"):
        f = Path(src["file"])
        text = f.read_text()
        classes = orc.declared_classes(text)
        if src.get("realize", True):
            ora = gen_run.oracle_for(f, text, src["cache"], True, Path(src["aug"]))
        else:
            ora = orc.oracle(f, src["cache"])
        types = None
        single = ora.get("oracle_policy") == "hermit-only"
        if single != (tier == "H"):
            raise SystemExit(f"{src['id']}: tier {tier} with oracle_policy "
                             f"{ora.get('oracle_policy')!r}: H is exactly the hermit-only rows")
        if tier in ("G", "C", "H"):
            if ora["verdict"] != "agree":
                raise SystemExit(f"{src['id']}: tier {tier} needs peer agreement, "
                                 f"got {ora['verdict']}")
            ans = ora["answer"]
            if (ora.get("types") or {}).get("verdict") == "agree":
                types = ora["types"]["types"]
            prov = ("single oracle: HermiT only (Konclude has no xsd:pattern support); "
                    "patterns in the ASCII brics ∩ XSD 1.1 subset" if single
                    else "agree: Konclude ∩ HermiT")
        else:
            ans = hermit_answer(ora["hermit"])
            if ans is None:
                raise SystemExit(f"{src['id']}: HermiT gave no answer")
            if src.get("realize", True) and ans["consistent"]:
                aug, nmap = gen_run.augment(text)
                ap = Path(src["aug"]) / f"{orc.sha(aug)[:20]}.ofn"
                full = orc.oracle(ap, src["cache"])
                types = gen_run.peer_types(full["hermit"], classes, nmap)
            prov = f"hand: HermiT adopted, {src['proof']}"
        if src.get("inplace"):
            dest = f.resolve()  # already in the repo (e.g. the laws fixtures): not copied
        else:
            dest = dest_cases / f"{src['id']}.ofn"
            shutil.copyfile(f, dest)
        row = {"id": src["id"], "tier": tier, "src": str(dest.relative_to(REPO)),
               "sha256": sha_file(dest), "provenance": prov, "classes": sorted(classes),
               "oracle": ans, "excluded": [], "types": types,
               "surfaces": src.get("surfaces", ["classify", "consistent", "realize"]),
               "origin": src.get("origin", str(f))}
        if single:
            row["oracle_policy"] = "hermit-only"
    else:
        ofn_text = Path(src["ofn"]).read_text()
        classes = orc.declared_classes(ofn_text)
        if src.get("peer_input") == "ofn":
            # A peer misreads the raw serialisation (Konclude on wine's DTD entities: it loses
            # AlsatianWine ⊑ Wine), so both peers read the ROBOT conversion. Before choosing
            # this, check that rustdl answers the same on both forms (MANIFEST.md).
            ora = orc.oracle(src["ofn"], src["cache"])
            k, h, unscored = ora["konclude"], ora["hermit"], set()
        else:
            k, h, unscored = raw_peers(src["raw"], classes, src["cache"])
        classes = classes - unscored
        if k.get("status") != "ok" or h.get("status") != "ok":
            raise SystemExit(f"{src['id']}: a peer failed ({k.get('status')}, {h.get('status')})")
        if k["consistent"] != h["consistent"]:
            raise SystemExit(f"{src['id']}: the peers disagree on consistency")
        if not k["consistent"]:
            ans, excluded = {"consistent": False}, []
        else:
            ans, excluded = per_item(k, h)
        row = {"id": src["id"], "tier": "R", "src": src["src"], "sha256": sha_file(src["raw"]),
               "provenance": ("per item: Konclude ∩ HermiT on the "
                              + ("ROBOT OFN conversion" if src.get("peer_input") == "ofn"
                                 else "pinned bytes (class universe from the ROBOT OFN "
                                      "conversion)")
                              + f", conversion sha256 {sha_file(src['ofn'])[:16]}"),
               "classes": sorted(classes), "oracle": ans, "excluded": excluded, "types": None,
               "surfaces": src["surfaces"], "origin": src["src"],
               "unscored_classes": sorted(unscored)}
    nq = src.get("queries", [1, 1])
    row["queries"] = pick_queries(rng, row["oracle"], set(row["classes"]), *nq)
    return row


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--sources", required=True)
    ap.add_argument("--dest", default=str(REPO / "tests" / "soundness-net"))
    ap.add_argument("--seed", type=int, default=20261211)
    ap.add_argument("--append", action="store_true",
                    help="add rows to the existing expected.jsonl, keeping its rows verbatim")
    a = ap.parse_args()
    dest = Path(a.dest)
    (dest / "cases").mkdir(parents=True, exist_ok=True)
    rows = []
    kept = {}
    if a.append:
        for line in (dest / "expected.jsonl").read_text().splitlines():
            kept[json.loads(line)["id"]] = line
    for src in json.loads(Path(a.sources).read_text()):
        rng = random.Random(f"{a.seed}:{src['id']}")
        rows.append(row_for(src, dest / "cases", rng))
    ids = [r["id"] for r in rows]
    assert len(ids) == len(set(ids)), "duplicate fixture ids"
    assert not set(ids) & set(kept), f"ids already present: {sorted(set(ids) & set(kept))}"
    lines = dict(kept)
    lines.update({r["id"]: json.dumps(r, sort_keys=True, ensure_ascii=False) for r in rows})
    (dest / "expected.jsonl").write_text("".join(lines[i] + "\n" for i in sorted(lines)))
    print(f"wrote {len(rows)} rows ({len(kept)} kept) to {dest / 'expected.jsonl'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
