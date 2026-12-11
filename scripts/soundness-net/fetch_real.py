#!/usr/bin/env python3
"""Fetch the soundness net's real ontologies by pinned URL and sha256 (#363).

`tests/soundness-net/real.tsv` lists, per ontology, the URLs to try in order and the sha256
of the bytes. Every download is checked against its sha256 and a mismatch fails loudly. The
files are not committed (licences), so CI fetches them and caches them on the hash of
`real.tsv`.

Rows whose `post` column is `strip-imports:<src>` are built from a fetched source by dropping
its `<owl:imports` lines, byte for byte. This is used for wine, from the W3C OWL Guide, which
imports food. rustdl does not resolve imports, and the peers must see the same bytes. The
result's sha256 is pinned like any download.

Usage: fetch_real.py --dest DIR [--tsv tests/soundness-net/real.tsv]
Stdlib only.
"""
import argparse
import hashlib
import sys
import time
import urllib.request
from pathlib import Path

UA = "rustdl-soundness-net (+https://github.com/MaastrichtU-IDS/rustdl)"


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def read_tsv(path):
    rows = []
    for line in Path(path).read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        f = line.split("\t")
        if f[0] == "slug":
            continue
        slug, file, sha, urls, post = (f + [""] * 5)[:5]
        rows.append({"slug": slug, "file": file, "sha256": sha,
                     "urls": [u for u in urls.split(" ") if u], "post": post})
    return rows


def download(urls, want):
    errors = []
    for url in urls:
        for attempt in range(3):
            try:
                req = urllib.request.Request(url, headers={"User-Agent": UA})
                with urllib.request.urlopen(req, timeout=120) as r:
                    data = r.read()
            except Exception as e:  # noqa: BLE001 - every failure is reported, then retried
                errors.append(f"{url}: {e}")
                time.sleep(2 * (attempt + 1))
                continue
            got = sha256(data)
            if got == want:
                return data
            errors.append(f"{url}: sha256 {got}, pinned {want}")
            break  # a wrong body will not change on retry; try the next URL
    raise SystemExit("fetch_real: no URL gave the pinned bytes:\n  " + "\n  ".join(errors))


def strip_imports(data):
    """Drop every line holding an `<owl:imports` element. A byte-level step, so the output
    and its pinned sha256 do not depend on any XML serialiser."""
    lines = data.split(b"\n")
    kept = [ln for ln in lines if b"<owl:imports" not in ln]
    if len(kept) == len(lines):
        raise SystemExit("fetch_real: strip-imports found no owl:imports line")
    return b"\n".join(kept)


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--dest", required=True)
    ap.add_argument("--tsv", default=str(Path(__file__).resolve().parents[2]
                                         / "tests/soundness-net/real.tsv"))
    a = ap.parse_args()
    dest = Path(a.dest)
    dest.mkdir(parents=True, exist_ok=True)
    rows = read_tsv(a.tsv)
    by_slug = {r["slug"]: r for r in rows}
    built = {}
    for r in rows:  # sources first, in file order; merges after
        if r["post"]:
            continue
        p = dest / r["file"]
        if p.exists() and sha256(p.read_bytes()) == r["sha256"]:
            built[r["slug"]] = p.read_bytes()
            continue
        data = download(r["urls"], r["sha256"])
        p.write_bytes(data)
        built[r["slug"]] = data
        print(f"fetched {r['slug']}: {len(data)} bytes")
    for r in rows:
        if not r["post"]:
            continue
        kind, _, src = r["post"].partition(":")
        if kind != "strip-imports":
            raise SystemExit(f"fetch_real: unknown post step {r['post']!r}")
        data = strip_imports(built[src])
        got = sha256(data)
        if got != r["sha256"]:
            raise SystemExit(f"fetch_real: {r['slug']} built to sha256 {got}, pinned "
                             f"{r['sha256']} (source {src})")
        (dest / r["file"]).write_bytes(data)
        print(f"built {r['slug']}: {len(data)} bytes")
    missing = [s for s in by_slug if not (dest / by_slug[s]["file"]).exists()]
    if missing:
        raise SystemExit(f"fetch_real: missing after fetch: {missing}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
