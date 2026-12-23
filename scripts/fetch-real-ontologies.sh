#!/usr/bin/env bash
# Fetch the real-world ontology corpus used by the bench harness and
# convert each input into OWL functional syntax (.ofn) so the
# in-process bench binaries — which read OFN only — can consume them.
#
# Files land in `ontologies/real/` (gitignored). Re-running the script
# refreshes both the source download and the converted OFN.
#
# Conversion uses the obolibrary/robot Docker image. Override the tag
# with ROBOT_IMAGE=... if you need to pin a different version.
#
# See `docs/real-ontology-corpus.md` for the source list, sizes, and
# rationale.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$REPO_ROOT/ontologies/real"
ROBOT_IMAGE="${ROBOT_IMAGE:-obolibrary/robot:v1.9.6}"

mkdir -p "$OUT"

# Each entry: <slug>|<source URL>|<downloaded filename>|<sha256 of the download>[|<fallback URL>]
# The OFN output is always <slug>.ofn.
#
# Every download is pinned (#363): a versioned URL where one exists, and always a sha256,
# checked after the fetch, with a Wayback Machine copy as the fallback. A stored closure
# (`konclude-input/*-classified.owx`) is only valid for the bytes it was computed from, and
# "latest" URLs used to let a re-fetch change the input under it silently. If upstream
# changes, the fetch now fails: re-pin on purpose and regenerate the oracles
# (scripts/konclude-oracle.sh). The soundness-net CI job uses the same pins
# (tests/soundness-net/real.tsv).
#   sio:    the 1.64 release, pinned to a commit of its repo: every versioned
#           semanticscience.org URL redirects to the latest release. Regenerate
#           konclude-input/sio-classified.owx after re-fetching.
#   ro:     the 2026-09-04 release PURL.
#   family: the Manchester server is unreliable (503s), so a Wayback snapshot is primary.
#   sulo, go-basic: no versioned URL resolves; pinned by sha256 only (0.2.14; 2026-07-26).
SOURCES=(
    "sio|https://raw.githubusercontent.com/MaastrichtU-IDS/semanticscience/36eb02dd700c79c9f39a372a8851c3cec2625fec/ontology/sio/release/sio-release.owl|sio.owl|b06eed118ff809099c1e3772f6b83958264d031a496619f62bf0b0b0b9f6ffce"
    "sulo|https://w3id.org/sulo/sulo.ttl|sulo.ttl|433c83980ff2c37f241f8150d5525b84caeed9fa87825ff30341716c93c25a5e"
    "family|https://web.archive.org/web/20260312112433id_/http://www.cs.man.ac.uk/~stevensr/ontology/family.rdf.owl|family.rdf.owl|2caff4a8fa89547401c56cde66d4892c8580f684e7e83182e16edfb8a9fab715|https://www.cs.man.ac.uk/~stevensr/ontology/family.rdf.owl"
    # Pizza v2.0 pinned to a commit: protege.stanford.edu is unreachable from some
    # hosts, and the repo's next commit (4922ecbd, 2025) renames every IRI. This
    # revision reproduces the documented closure (pizza 499 = Konclude 499).
    # After refetching, regenerate its oracle (scripts/konclude-oracle.sh): an
    # existing konclude-input/pizza-classified.owx from another pizza vintage
    # would make the closure-diff and per-pair nets diff the wrong pair.
    "pizza|https://raw.githubusercontent.com/owlcs/pizza-ontology/dc48fca9142ab9ba63fb2cfb8732c1129278ffdf/pizza.owl|pizza.owl|f1af596252f2e2a9f2df85bc64a9384dcf88a558084c25add5ffedca163ba45a"
    "ro|https://purl.obolibrary.org/obo/ro/releases/2026-09-04/ro.owl|ro.owl|9a3190d49564743aa00f0b0f2e2d9c5fc5673ac7bb3c369284bf490294d42f77"
    "go-basic|https://purl.obolibrary.org/obo/go/go-basic.obo|go-basic.obo|b08d45b268b8c24ccb2513dbbbc7d4df9f6521c099b413f79eb31e06e0fa3bcc"
)

# fetch_pinned <url> <out> <sha256> [fallback-url ...]: the URL, any fallbacks, then the URL's
# Wayback copy; fail unless one of them gives exactly the pinned bytes. (A Wayback copy is not
# always byte-identical: sulo's differs today, so it only helps where it matches.)
fetch_pinned() {
    local url="$1" out="$2" want="$3" got
    shift 3
    for u in "$url" "$@" "https://web.archive.org/web/2026id_/$url"; do
        if curl -sS --fail --max-time 300 -L -o "$out" "$u"; then
            got=$(sha256sum "$out" | cut -d' ' -f1)
            [[ "$got" == "$want" ]] && return 0
            echo "    sha256 mismatch from $u: got $got, pinned $want" >&2
        fi
    done
    echo "ERROR: no source gave the pinned bytes for $out. If upstream changed on purpose," >&2
    echo "       re-pin it here and in tests/soundness-net/real.tsv, then regenerate its oracle." >&2
    return 1
}

fetch_one() {
    # Called as `fetch_one … || failed+=…`, so `set -e` is off in here: every step returns.
    local slug url src sha fallback
    IFS='|' read -r slug url src sha fallback <<<"$1"

    echo "==> $slug"
    echo "    fetch: $url"
    # shellcheck disable=SC2086  # an empty $fallback adds no argument
    fetch_pinned "$url" "$OUT/$src" "$sha" $fallback || return 1
    local bytes
    bytes=$(stat -c%s "$OUT/$src")
    printf "    saved: ontologies/real/%s (%s bytes)\n" "$src" "$bytes"

    echo "    convert -> $slug.ofn"
    docker run --rm \
        -v "$OUT:/work" -w /work \
        "$ROBOT_IMAGE" \
        robot convert --input "$src" --format ofn --output "$slug.ofn" >/dev/null || return 1
    local ofn_bytes
    ofn_bytes=$(stat -c%s "$OUT/$slug.ofn")
    printf "    saved: ontologies/real/%s.ofn (%s bytes)\n" "$slug" "$ofn_bytes"
}

# One source that fails (a changed upstream, an outage) does not stop the others; the script
# lists the failures and exits non-zero at the end.
failed=()
for entry in "${SOURCES[@]}"; do
    fetch_one "$entry" || failed+=("${entry%%|*}")
done

# Wine needs special handling: the W3C OWL-guide wine ontology imports
# food, and food circularly imports wine. ROBOT hangs trying to resolve
# those web imports, so we fetch both, strip the `owl:imports` triples,
# and merge them locally into one self-contained ontology. SHOIN(D) —
# nominal- + disjointness-heavy; the corpus's expressivity stressor for
# nominal/value-restriction reasoning. See docs/real-ontology-corpus.md.
fetch_wine() {
    echo "==> wine (W3C wine+food, merged)"
    local base="https://www.w3.org/TR/2003/PR-owl-guide-20031209"
    fetch_pinned "$base/wine" "$OUT/wine.rdf" \
        bb1666593f9d7ba2ec9cb06dd4fcc17751ac8d523dc33ce22bcee6beeda778eb || return 1
    fetch_pinned "$base/food" "$OUT/food.rdf" \
        64af31d99ee62f58b7daa18977bbb27973c67a717d5d6317f42400bd53504184 || return 1
    # Strip circular owl:imports so ROBOT does not try to resolve them
    # over the network (food imports wine imports food).
    grep -v 'owl:imports' "$OUT/wine.rdf" > "$OUT/wine-noimport.rdf"
    grep -v 'owl:imports' "$OUT/food.rdf" > "$OUT/food-noimport.rdf"
    echo "    merge wine+food -> wine.ofn"
    docker run --rm \
        -v "$OUT:/work" -w /work \
        "$ROBOT_IMAGE" \
        robot merge --input wine-noimport.rdf --input food-noimport.rdf \
              convert --format ofn --output wine.ofn >/dev/null || return 1
    rm -f "$OUT/wine-noimport.rdf" "$OUT/food-noimport.rdf"
    printf "    saved: ontologies/real/wine.ofn (%s bytes)\n" "$(stat -c%s "$OUT/wine.ofn")"
}
fetch_wine || failed+=(wine)

# bibtex: a datatype-heavy fixture (41 DataMinCardinality + 40
# DataPropertyDomain + 39 DataPropertyRange, 15 classes) extracted from
# the ORE-2015 sample (ore_ont_3341 = edu.mit.visus.bibtex). Exercises
# Phase-D classification on real data; rustdl matches HermiT (FP=0,
# MISSED=0). See docs/corpus-datatype-2026-06-06.md. Requires the
# (gitignored) ore2015_sample.zip in ontologies/external/.
fetch_bibtex() {
    local zip="$REPO_ROOT/ontologies/external/ore2015_sample.zip"
    if [[ ! -f "$zip" ]]; then
        echo "==> bibtex: SKIP (ore2015_sample.zip not present)"
        return
    fi
    echo "==> bibtex (ORE ore_ont_3341, edu.mit.visus.bibtex)"
    local tmp
    tmp="$(mktemp -d)"
    unzip -o -j "$zip" 'pool_sample/files/ore_ont_3341.owl' -d "$tmp" >/dev/null
    cp "$tmp/ore_ont_3341.owl" "$OUT/bibtex-in.owl"
    docker run --rm -v "$OUT:/work" -w /work "$ROBOT_IMAGE" \
        robot convert --input bibtex-in.owl --format ofn --output bibtex.ofn >/dev/null
    rm -f "$OUT/bibtex-in.owl"
    rm -rf "$tmp"
    printf "    saved: ontologies/real/bibtex.ofn (%s bytes)\n" "$(stat -c%s "$OUT/bibtex.ofn")"
}
fetch_bibtex

cat <<EOF

Done. Files in $OUT:
$(ls -lh "$OUT")
EOF
if ((${#failed[@]})); then
    echo "FAILED: ${failed[*]} (see the errors above)" >&2
    exit 1
fi
