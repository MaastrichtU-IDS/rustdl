#!/usr/bin/env python3
"""The soundness net's checker (#363): run rustdl on the stored fixtures and gate the answers.

CI never runs HermiT or Konclude. `tests/soundness-net/expected.jsonl` stores what both peers
entail (or a hand adjudication), per fixture. This script runs the CLI on every fixture and
surface, turns each answer into items, and compares the items with the stored oracle.

Items (the normal form `scripts/gen` uses):
    KB             the KB is inconsistent
    unsat|C        C is unsatisfiable
    te|C           C is equivalent to owl:Thing
    pair|C|D       C ⊑ D, closed, among the fixture's named classes; pairs with an unsat
                   subject or a Thing-equivalent target are implied by those items and elided
    type|i|C       i is an instance of C (realize; individuals the oracle types)
An inconsistent answer entails every item, so when either side says KB only KB is compared.

Outcomes, per (fixture, surface, item):
    FP                  rustdl answers an item the oracle denies: FAIL unless known.tsv lists it
                        under an open issue (`#N`).
    MISS, unsignalled   an oracle item is absent and the answer carries none of its surface's
                        completeness signals (SIGNALS below): FAIL unless listed under `#N`.
    MISS, signalled     FAIL unless known.tsv lists it (`#N` or `freeze`): the ratchet.
    stale known row     a listed row that no longer occurs. A `freeze` row: FAIL until it is
                        removed, so the ratchet tightens instead of hiding a later regression.
                        A `#N` row: a warning (the fix landed: close the issue, drop the row).
    de-certification    `completeness_guaranteed` false on a fixture frozen as certified: FAIL.
    error               a timeout (a hang: every fixture finishes in seconds), an unexpected exit
                        code, unparsable JSON or a missing JSON key (schema drift): FAIL. A
                        timeout a `HANG` row lists under `#N` is a warning. Exit 3 with JSON is
                        a signalled give-up, read like exit 0. An error exit saying "ontology
                        is inconsistent" is the answer KB, on every surface.
    tier P              no oracle (input outside OWL 2 DL): each surface must finish and report
                        the row's `expect` fields; a field that differs is an unsignalled MISS.

Tier H (`oracle_policy: hermit-only`, #722 PR4) stores one oracle: HermiT alone, because
Konclude has no `xsd:pattern` support. Its rows are judged like any other (the stored answer is
HermiT's, mirrored into both slots), so an FP or an unsignalled miss still FAILs. But one oracle
cannot certify completeness: a hermit-only fixture is never frozen into certified.txt, and a
certified.txt that names one is refused. An FP on tier H is a claim against HermiT alone; settle
it from the semantics before treating it as a reasoner bug. Any other `oracle_policy` value is
refused, so a new policy has to be taught here first.

`prophier` is `property-hierarchy --json`, run wherever a fixture lists `consistent` (#732). No
oracle stores property subsumptions, so it is scored on the KB item alone, against the same stored
consistency verdict.

Only classify runs with unbounded budgets (`--pair-timeout-ms 0 --global-timeout-ms 0`); the
other surfaces have no such flags and run at their defaults. A cut there is signalled.
    stale input         the input's sha256 differs from expected.jsonl's: FAIL.

`--mode defaults` is the second pass: shipped defaults (no budget flags, default threads), FP
only, because an FP does not depend on timing and a miss can. Tier P is checked too: its signal
is read off the input, not cut by a budget.

`--early-answers off` sets `RUSTDL_SHARED_MODEL=0`, `RUSTDL_SAT_INVERSE=0` and `RUSTDL_UNREAD_ROLES=0`
for every call. All are on by default. The first two answer before the hypertableau and the main
tableau are asked, and the third keeps axioms from every engine, so without this run a fault in the
engines could stay hidden. Known rows and certificates are the same in both
runs. Each JSON answer must show which run it is from (EARLY_KEYS), else it is an error.

`--self-test` replays scripted answers through a fake binary (one scenario per outcome row);
`sabotage.py` loosens each rule in turn and checks the self-test notices.

Usage:
    check.py --bin target/ci-net/rustdl --real-dir DIR [--jobs 4] [--mode full|defaults]
             [--early-answers on|off] [--verdicts FILE] [--only ID ...] [--write-known]
Stdlib only, apart from scripts/owl_readers.py (also stdlib only).
"""
import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(REPO / "scripts"))
from owl_readers import THING, closure  # noqa: E402

DATA = REPO / "tests" / "soundness-net"
CALL_TIMEOUT = 120
# (case, surface): a limit of its own, in seconds, for a call that is known to need more and does
# finish. `r-ro perpair` asks the tableau about every pair of ro.owl: 117 to 143 CPU-s on one thread
# when measured alone (2026-12-31), whatever the early answers. On a CI runner with four calls side
# by side that is around the common limit, and it went over it.
OWN_TIMEOUT = {("r-ro", "perpair"): 360}
INCONSISTENT_ERR = "ontology is inconsistent"
UNBOUNDED = ["--pair-timeout-ms", "0", "--global-timeout-ms", "0"]

# `--early-answers off`: the environment, and the JSON keys that show whether an answer had them. By
# default only these commands have them; no other command may have such a key.
EARLY_OFF = {"RUSTDL_SHARED_MODEL": "0", "RUSTDL_SAT_INVERSE": "0", "RUSTDL_UNREAD_ROLES": "0"}
EARLY_KEYS = ("saturation_inverse_cuts", "shared_model", "unread_existentials")
EARLY_IN = {"classify": EARLY_KEYS, "consistent": EARLY_KEYS[:1]}

# Per surface: the JSON fields that declare the answer may be incomplete. Read with strict key
# access (a missing key is schema drift and fails the run). `cg` means `completeness_guaranteed`
# false is itself a signal. Fields that only concern direct types or telemetry are not listed.
SIGNALS = {
    "classify": {
        "cg": True,
        "fields": ["incomplete", "prep_timed_out", "conversion_timed_out", "parse_timed_out",
                   "trusted_sat_refutations", "consistency_undetermined",
                   "relies_on_trusted_consistency", "wedge_hierarchy_blind", "wedge_abox_blind",
                   "tbox_individuals_unseeded", "wedge_clauses_refused", "wedge_clauses_deferred",
                   "complex_disjoint_unverified", "consistency_wedge_clauses_refused",
                   "consistency_wedge_clauses_deferred", "derived_same_undecided",
                   "consistency_wedge_stalled", "no_verdict_pairs", "depth_capped_pairs",
                   "dropped", "collapsed_operands", "universal_role_ordinary",
                   "data_case_split_risk", "nonsimple_out_of_profile",
                   "unencoded_chain_block_sats",
                   "string_check_incomplete"],
    },
    "consistent": {
        "cg": False,
        "fields": ["incomplete", "relies_on_trusted_consistency", "wedge_clauses_refused",
                   "wedge_clauses_deferred", "complex_disjoint_unverified", "no_verdict",
                   "dropped", "collapsed_operands", "universal_role_ordinary",
                   "data_case_split_risk", "nonsimple_out_of_profile",
                   "unencoded_chain_block_sats",
                   "string_check_incomplete"],
    },
    "realize": {
        "cg": False,
        "fields": ["incomplete", "depth_capped", "witness_prune_active",
                   "witness_prune_may_drop", "relies_on_trusted_consistency",
                   "complex_disjoint_unverified", "no_verdict", "saturation_only", "dropped",
                   "universal_role_ordinary", "data_case_split_risk",
                   "unencoded_chain_block_sats",
                   "string_check_incomplete"],
    },
    "prophier": {
        "cg": False,
        "fields": ["incomplete", "consistency_undetermined", "relies_on_trusted_consistency",
                   "dropped", "universal_role_ordinary", "data_case_split_risk",
                   "unencoded_chain_block_sats",
                   "string_check_incomplete"],
    },
    "query": {
        "cg": True,
        "fields": ["incomplete", "relies_on_trusted_consistency", "complex_disjoint_unverified",
                   "consistency_undetermined", "no_verdict", "universal_role_ordinary",
                   "data_case_split_risk", "unencoded_chain_block_sats"],
    },
}


def raised(j, field):
    """Is a signal field set? Strict: a missing key raises KeyError."""
    v = j[field]
    if field == "collapsed_operands":
        return bool(v["axioms"])
    return bool(v)


def signals(j, surface):
    spec = SIGNALS[surface]
    out = [f for f in spec["fields"] if raised(j, f)]
    if spec["cg"] and not j["completeness_guaranteed"]:
        out.append("not-certified")
    return out


# ------------------------------------------------------------------ items
def classify_items(j, classes):
    if not j["consistent"]:
        return {"KB"}
    unsat = set(j["unsatisfiable"]) & classes
    te, groups = set(), []
    for g in j["equivalent_groups"]:
        if THING in g:
            te |= set(g) - {THING}
        else:
            groups.append(g)
    edges = [tuple(e) for e in j["direct_subsumptions"]]
    te |= {t for s, t in edges if s == THING}
    te &= classes
    clo = {(s, t) for s, t in closure(edges, groups) if s in classes and t in classes}
    return ({f"unsat|{c}" for c in unsat} | {f"te|{c}" for c in te}
            | {f"pair|{s}|{t}" for s, t in clo if s not in unsat and t not in te})


def oracle_items(o):
    if not o["consistent"]:
        return {"KB"}
    return ({f"unsat|{c}" for c in o["unsat"]} | {f"te|{c}" for c in o["thing_equiv"]}
            | {f"pair|{s}|{t}" for s, t in o["pairs"]})


def implied(item, items):
    """Is `item` implied by `items` through the elision rule (unsat subject, ⊤ target)?"""
    if not item.startswith("pair|"):
        return False
    _, s, t = item.split("|")
    return f"unsat|{s}" in items or f"te|{t}" in items


def compare(mine, truth, excluded):
    """(FP items, MISS items) between an answer and the oracle, both as item sets."""
    if "KB" in mine or "KB" in truth:
        mine, truth = mine & {"KB"}, truth & {"KB"}
    fp = sorted(i for i in mine - truth if i not in excluded and not implied(i, truth))
    miss = sorted(i for i in truth - mine if i not in excluded and not implied(i, mine))
    return fp, miss


# ------------------------------------------------------------------ running
def run(binary, args, env_extra, defaults, limit):
    env = {k: v for k, v in os.environ.items() if not k.startswith("RUSTDL_")}
    if not defaults:
        env["RAYON_NUM_THREADS"] = "1"
    env.update(env_extra)
    try:
        p = subprocess.run([binary, *args], capture_output=True, text=True, env=env,
                           timeout=limit)
    except subprocess.TimeoutExpired:
        return None
    return p


def fixture_path(case, real_dir):
    """`real/<file>` is a fetched ontology; any other `src` is a path from the repo root."""
    src = case["src"]
    if src.startswith("real/"):
        return Path(real_dir) / src[len("real/"):]
    return REPO / src


class Result:
    def __init__(self, case_id):
        self.case = case_id
        self.rows = []      # (surface, item, outcome, detail)
        self.verdict = []   # deterministic digest lines for --verdicts
        self.guaranteed = None  # classify's completeness_guaranteed, for the freeze

    def add(self, surface, item, outcome, detail=""):
        self.rows.append((surface, item, outcome, detail))


def check_profile(case, path, r, defaults, call):
    """Tier P: input outside OWL 2 DL, so no oracle. Each surface must finish (no hang, no
    crash) and report what the row's `expect` says: the out-of-profile signal. The signal is
    read off the input, not cut by a budget, so the defaults pass checks it too."""
    for surface, want in sorted(case["expect"].items()):
        args = [surface, "--json"] + (UNBOUNDED if surface == "classify" else []) + [str(path)]
        j, _ = call(surface, args)
        if j == "inconsistent":  # an error exit, no JSON, so no signal
            r.add(surface, "KB", "MISS-unsignalled",
                  "out-of-profile input reported inconsistent with no JSON signal")
            continue
        if not isinstance(j, dict):
            continue
        for field, v in sorted(want.items()):
            if field not in j:
                r.add(surface, "-", "error", f"missing JSON key {field}")
                continue
            ok = bool(j[field]) if v == "nonzero" else j[field] == v
            r.verdict.append(f"{r.case}\t{surface}\t{field}\t{j[field]!r}")
            if not ok:
                r.add(surface, field, "MISS-unsignalled",
                      f"out-of-profile input: {field} = {j[field]!r}, expected {v!r}")
    return r


def check_case(case, binary, real_dir, mode, early=True):
    r = Result(case["id"])
    path = fixture_path(case, real_dir)
    if not path.exists():
        r.add("input", "-", "error", f"missing input {path}")
        return r
    sha = hashlib.sha256(path.read_bytes()).hexdigest()
    if sha != case["sha256"]:
        r.add("input", "-", "error", f"sha256 {sha[:12]} != expected {case['sha256'][:12]}")
        return r
    defaults = mode == "defaults"
    classes = set(case["classes"])
    o = case["oracle"] or {"consistent": False}  # tier P has no oracle: truth is {KB}, unused
    truth = oracle_items(o)
    excluded = set(case.get("excluded", []))
    # classify --json has no owl:Thing node, so it never states `C ≡ ⊤` (the closure-diff net
    # excludes these classes too, oracle_diff.rs). `te|C` stays in `truth` for the elision
    # rule and is not scored on classify; export.py adds a `subclass-expr owl:Thing C` query.
    cls_excluded = excluded | {i for i in truth if i.startswith("te|")}

    def gate(surface, sig_surface, j, mine, truth_, signal_list=None, excl=None):
        fp, miss = compare(mine, truth_, excluded if excl is None else excl)
        sig = signals(j, sig_surface) if signal_list is None else signal_list
        r.verdict.append(f"{case['id']}\t{surface}\t{len(mine)}\t"
                         f"{hashlib.sha256(chr(10).join(sorted(mine)).encode()).hexdigest()[:16]}"
                         f"\t{','.join(sorted(sig))}")
        for i in fp:
            r.add(surface, i, "FP")
        if defaults:
            return
        for i in miss:
            r.add(surface, i, "MISS-signalled" if sig else "MISS-unsignalled",
                  ",".join(sig))

    def call(surface, args, env_extra=None, ok_rcs=(0, 3)):
        # Exit 3 is a signalled give-up (no verdict, incomplete) on every surface; its JSON
        # carries the signal. Without parseable JSON it is still an error.
        off = {} if early else EARLY_OFF
        limit = OWN_TIMEOUT.get((case["id"], surface), CALL_TIMEOUT)
        p = run(binary, args, {**off, **(env_extra or {})}, defaults, limit)
        if p is None:
            r.add(surface, "-", "error", f"timeout after {limit}s (hang)")
            return None, None
        if p.returncode == 1 and INCONSISTENT_ERR in p.stderr:
            return "inconsistent", p
        if p.returncode not in ok_rcs:
            r.add(surface, "-", "error", f"exit {p.returncode}: {p.stderr.strip()[-200:]}")
            return None, None
        try:
            j = json.loads(p.stdout)
        except json.JSONDecodeError as e:
            r.add(surface, "-", "error", f"bad JSON: {e}")
            return None, None
        due = EARLY_IN.get(args[0], ()) if early else ()
        for key in EARLY_KEYS:
            if (key in j) != (key in due):
                r.add(surface, "-", "error", f"JSON key {key} is {'present' if key in j else 'absent'}"
                      f" with --early-answers {'on' if early else 'off'}")
        return j, p

    if case.get("tier") == "P":
        return check_profile(case, path, r, defaults, call)
    surfaces = case["surfaces"]
    try:
        if "classify" in surfaces:
            args = ["classify", "--json"] + ([] if defaults else UNBOUNDED) + [str(path)]
            j, _ = call("classify", args)
            # An error exit saying "inconsistent" is an answer, not a missing one: KB only.
            if j == "inconsistent":
                gate("classify", "classify", {}, {"KB"}, truth, signal_list=[],
                     excl=cls_excluded)
            elif isinstance(j, dict):
                gate("classify", "classify", j, classify_items(j, classes), truth,
                     excl=cls_excluded)
                r.guaranteed = j["completeness_guaranteed"]
                if case.get("certified") and not defaults and not j["completeness_guaranteed"]:
                    r.add("classify", "-", "de-certified")
        if "perpair" in surfaces:
            args = ["classify", "--json"] + ([] if defaults else UNBOUNDED) + [str(path)]
            j, _ = call("perpair", args, {"RUSTDL_CLASSIFY_VERIFY_REFUTATIONS": "1"})
            if j == "inconsistent" or isinstance(j, dict):
                # The per-pair path's FP gate (#76): misses are classify's business.
                mine = {"KB"} if j == "inconsistent" else classify_items(j, classes)
                fp, _ = compare(mine, truth, cls_excluded)
                for i in fp:
                    r.add("perpair", i, "FP")
        if "consistent" in surfaces:
            j, _ = call("consistent", ["consistent", "--json", str(path)])
            if j == "inconsistent":
                gate("consistent", "consistent", {}, {"KB"}, {"KB"} & truth, signal_list=[])
            elif isinstance(j, dict):
                gate("consistent", "consistent", j, {"KB"} if not j["consistent"] else set(),
                     {"KB"} if "KB" in truth else set())
            # #732: property-hierarchy answers no consistency question, but an inconsistent
            # KB entails every property pair, so it must error or flag one.
            j, _ = call("prophier", ["property-hierarchy", "--json", str(path)])
            if j == "inconsistent":
                gate("prophier", "prophier", {}, {"KB"}, {"KB"} & truth, signal_list=[])
            elif isinstance(j, dict):
                gate("prophier", "prophier", j, set(), {"KB"} & truth)
        if "realize" in surfaces:
            j, p = call("realize", ["realize", "--json", str(path)])
            if j == "inconsistent":
                gate("realize", "realize", {}, {"KB"}, {"KB"} & truth, signal_list=[])
            elif isinstance(j, dict):
                types = case.get("types")
                mine = set()
                if types is not None:
                    for ind in j["individuals"]:
                        if ind["iri"] in types:
                            mine |= {f"type|{ind['iri']}|{c}" for c in ind["types"]
                                     if c in classes}
                    want = ({f"type|{i}|{c}" for i, cs in types.items() for c in cs}
                            if "KB" not in truth else {"KB"})
                else:
                    want = {"KB"} & truth
                gate("realize", "realize", j, mine, want)
        for q in case.get("queries", []):
            if "KB" in truth:
                continue  # every query is entailed on an inconsistent KB: consistency covers it
            if q["q"] == "sat":
                surface = f"sat|{q['c']}"
                j, _ = call(surface, ["sat-expr", "--json", str(path), f"<{q['c']}>"])
                item = f"unsat|{q['c']}"
                held = q["unsat"]
                if j == "inconsistent":
                    r.add(surface, "KB", "FP")
                elif isinstance(j, dict):
                    gate(surface, "query", j, set() if j["satisfiable"] else {item},
                         {item} if held else set())
            else:
                surface = f"sub|{q['sub']}|{q['sup']}"
                j, _ = call(surface, ["subclass-expr", "--json", str(path), f"<{q['sub']}>",
                                      f"<{q['sup']}>"])
                item = f"pair|{q['sub']}|{q['sup']}"
                if j == "inconsistent":
                    r.add(surface, "KB", "FP")
                elif isinstance(j, dict):
                    gate(surface, "query", j, {item} if j["entailed"] else set(),
                         {item} if q["holds"] else set())
    except KeyError as e:
        r.add("schema", "-", "error", f"missing JSON key {e}")
    return r


# ------------------------------------------------------------------ known misses
def read_known(path):
    rows = {}
    if not Path(path).exists():
        return rows
    for line in Path(path).read_text().splitlines():
        if not line.strip() or line.startswith("#"):
            continue
        f = line.split("\t")
        if f[0] == "case":
            continue
        case, surface, item, kind, ref = f[:5]
        note = f[5] if len(f) > 5 else ""
        ok_ref = re.fullmatch(r"#\d+", ref) or (ref == "freeze" and kind == "MISS")
        if kind not in ("FP", "MISS", "HANG") or not ok_ref:
            raise SystemExit(f"{path}: bad row {line!r}: kind is FP|MISS|HANG, ref is #N "
                             "(or `freeze` for a MISS)")
        rows[(case, surface, item, kind)] = (ref, note)
    return rows


def judge(results, known, mode, selected):
    """Apply known.tsv. Returns (failures, warnings, counts)."""
    fails, warns = [], []
    counts = {"FP": 0, "MISS-signalled": 0, "MISS-unsignalled": 0, "known": 0}
    seen = set()
    for r in results:
        for surface, item, outcome, detail in r.rows:
            if outcome in ("error", "de-certified"):
                # A hang may be allowlisted under an issue (`HANG` row with a `#N` ref); any
                # other error, and a hang without one, fails.
                key = (r.case, surface, item, "HANG")
                ref = known.get(key, (None, ""))[0]
                if detail.startswith("timeout") and ref and ref.startswith("#"):
                    seen.add(key)
                    counts["known"] += 1
                    warns.append(f"{r.case}\t{surface}\t{item}\thang (known: {ref})")
                else:
                    fails.append(f"{r.case}\t{surface}\t{outcome}\t{detail}")
                continue
            kind = "FP" if outcome == "FP" else "MISS"
            key = (r.case, surface, item, kind)
            seen.add(key)
            counts[outcome] += 1
            ref = known.get(key, (None, ""))[0]
            if ref and ref.startswith("#"):
                counts["known"] += 1
                warns.append(f"{r.case}\t{surface}\t{item}\t{outcome} (known: {ref})")
            elif ref == "freeze" and outcome == "MISS-signalled":
                counts["known"] += 1
            elif ref == "freeze":
                fails.append(f"{r.case}\t{surface}\t{item}\t{outcome}: a frozen miss lost its "
                             f"signal ({detail or 'none'})" if kind == "MISS" else
                             f"{r.case}\t{surface}\t{item}\tFP: a `freeze` row cannot cover an FP")
            else:
                fails.append(f"{r.case}\t{surface}\t{item}\t{outcome}"
                             + (f" [{detail}]" if detail else ""))
    if mode == "full":
        for key, (ref, note) in sorted(known.items()):
            if key[0] in selected and key not in seen:
                msg = (f"{key[0]}\t{key[1]}\t{key[2]}\tstale known row ({key[3]}, {ref}): "
                       "it no longer occurs; remove it from known.tsv")
                # An issue-allowlisted row that now passes is good news to act on (close the
                # issue, drop the row): a warning. A stale `freeze` row breaks the ratchet.
                (warns if ref.startswith("#") else fails).append(msg)
    else:
        for key, (ref, note) in sorted(known.items()):
            if key[3] == "FP" and key[0] in selected and key not in seen:
                warns.append(f"{key[0]}\t{key[1]}\t{key[2]}\tknown FP not seen at defaults")
    return fails, warns, counts


ORACLE_POLICIES = (None, "hermit-only")


def certifiable(case):
    """Whether a fixture's oracle can freeze a completeness certificate: two oracles agreed.
    A single-oracle fixture (tier H) never can."""
    return case.get("oracle_policy") is None


def frozen_certified(results, cases):
    """The fixtures to freeze into certified.txt: certified complete on this run, and
    certifiable."""
    by_id = {c["id"]: c for c in cases}
    return sorted(r.case for r in results if r.guaranteed and certifiable(by_id[r.case]))


def write_known(results, known, path):
    """Rewrite known.tsv from this run: keep `#N` rows that still occur; add every signalled
    MISS as `freeze`. Refuses FPs and unsignalled misses without an issue."""
    refused, lines = [], []
    for r in results:
        for surface, item, outcome, detail in r.rows:
            if outcome == "de-certified":
                continue  # re-freezing accepts it: certified.txt drops the fixture
            if outcome == "error":
                ref, note = known.get((r.case, surface, item, "HANG"), (None, ""))
                if detail.startswith("timeout") and ref:
                    lines.append((r.case, surface, item, "HANG", ref, note))
                else:
                    refused.append(f"{r.case} {surface} {outcome} {detail}")
                continue
            kind = "FP" if outcome == "FP" else "MISS"
            ref, note = known.get((r.case, surface, item, kind), (None, ""))
            if ref and ref.startswith("#"):
                lines.append((r.case, surface, item, kind, ref, note))
            elif outcome == "MISS-signalled":
                lines.append((r.case, surface, item, kind, "freeze", detail))
            else:
                refused.append(f"{r.case} {surface} {item} {outcome}")
    if refused:
        print("refusing to write known.tsv; these need an issue row (#N) first:", file=sys.stderr)
        for x in refused:
            print("  " + x, file=sys.stderr)
        return 1
    head = ("# Known misses and FPs of the soundness net (#363). `#N`: an open issue covers it.\n"
            "# `freeze`: a signalled miss present when the fixture was frozen (the ratchet).\n"
            "# `HANG`: a timeout an open issue covers (`#N` only).\n"
            "# A stale `freeze` row fails the net until it is removed; a stale `#N` row warns.\n"
            "case\tsurface\titem\tkind\tref\tnote\n")
    Path(path).write_text(head + "".join("\t".join(x) + "\n" for x in sorted(set(lines))))
    print(f"wrote {path}: {len(set(lines))} rows")
    return 0


# ------------------------------------------------------------------ self-test
FAKE = r"""#!/usr/bin/env python3
import json, os, sys, time
from pathlib import Path
args = sys.argv[1:]
cmd = args[0]
path = next(a for a in args[1:] if a.endswith(".ofn"))
table = json.loads((Path(path).parent / "fake.json").read_text())
key = cmd + ("|" + "|".join(a for a in args[args.index(path) + 1:]) if cmd.endswith("-expr") else "")
t = table[Path(path).stem]
if os.environ.get("RUSTDL_CLASSIFY_VERIFY_REFUTATIONS") == "1" and "perpair" in t:
    key = "perpair"
sc = t.get(key) or t[cmd]
for opt, k, cmds in (("RUSTDL_SAT_INVERSE", "saturation_inverse_cuts", ("classify", "consistent")),
                     ("RUSTDL_SHARED_MODEL", "shared_model", ("classify",)),
                     ("RUSTDL_UNREAD_ROLES", "unread_existentials", ("classify",))):
    if "json" in sc and os.environ.get(opt) != "0" and cmd in cmds:
        sc["json"].setdefault(k, {})
for k in sc.get("drop", []) if "json" in sc else []:
    sc["json"].pop(k, None)
sc.get("json", {}).update(sc.get("force", {}))
time.sleep(sc.get("sleep", 0))
sys.stdout.write(json.dumps(sc["json"]) if "json" in sc else sc.get("stdout", ""))
sys.stderr.write(sc.get("stderr", ""))
sys.exit(sc.get("rc", 0))
"""


def _cls_json(**kw):
    j = {k: False for k in SIGNALS["classify"]["fields"]}
    j.update(trusted_sat_refutations=0, wedge_clauses_refused=0, wedge_clauses_deferred=0,
             complex_disjoint_unverified=0, string_check_incomplete=0,
             consistency_wedge_clauses_refused=0,
             consistency_wedge_clauses_deferred=0, derived_same_undecided=0,
             no_verdict_pairs=0, depth_capped_pairs=0, dropped={},
             collapsed_operands={"axioms": 0, "vacuous": 0}, nonsimple_out_of_profile=[],
             consistent=True, completeness_guaranteed=True, unsatisfiable=[],
             equivalent_groups=[], direct_subsumptions=[])
    j.update(kw)
    return j


def _con_json(**kw):
    j = {k: False for k in SIGNALS["consistent"]["fields"]}
    j.update(wedge_clauses_refused=0, wedge_clauses_deferred=0, complex_disjoint_unverified=0,
             string_check_incomplete=0,
             dropped={}, collapsed_operands={"axioms": 0, "vacuous": 0},
             nonsimple_out_of_profile=[], consistent=True)
    j.update(kw)
    return j


def _real_json(**kw):
    j = {k: False for k in SIGNALS["realize"]["fields"]}
    j.update(complex_disjoint_unverified=0, string_check_incomplete=0, dropped={}, individuals=[])
    j.update(kw)
    return j


def _ph_json(**kw):
    j = {k: False for k in SIGNALS["prophier"]["fields"]}
    j.update(dropped={}, object_properties={}, data_properties={}, structural_gaps=[],
             unencoded_chain_block_sats=0, string_check_incomplete=0)
    j.update(kw)
    return j


def _q_json(**kw):
    j = {k: False for k in SIGNALS["query"]["fields"]}
    j.update(complex_disjoint_unverified=0, completeness_guaranteed=True)
    j.update(kw)
    return j


def self_test():
    """Calibrate the gate: one scripted answer per outcome row, each must give exactly its
    outcome. A fake binary replays the answers, so this needs no build (CI runs it first)."""
    import contextlib
    import io
    import tempfile
    global CALL_TIMEOUT
    A, B, C = "urn:t#A", "urn:t#B", "urn:t#C"
    P_ROW = {"tier": "P", "classes": [], "expect": {
        "classify": {"completeness_guaranteed": False, "nonsimple_out_of_profile": "nonzero"},
        "consistent": {"nonsimple_out_of_profile": "nonzero"}}}
    edge = [[A, B]]
    base_or = {"consistent": True, "unsat": [], "thing_equiv": [], "pairs": [[A, B]]}
    scen = {  # name: (classify kw, consistent kw, oracle, extra case fields, extra scenarios)
        "ok": ({"direct_subsumptions": edge}, {}, base_or, {}, {}),
        "fp": ({"direct_subsumptions": edge + [[C, B]]}, {}, base_or, {}, {}),
        "miss_unsig": ({}, {}, base_or, {}, {}),
        "miss_sig": ({"completeness_guaranteed": False}, {}, base_or, {}, {}),
        "miss_frozen": ({"completeness_guaranteed": False}, {}, base_or, {}, {}),
        "lost_signal": ({}, {}, base_or, {}, {}),
        "stale": ({"direct_subsumptions": edge}, {}, base_or, {}, {}),
        "decert": ({"direct_subsumptions": edge, "completeness_guaranteed": False}, {},
                   base_or, {"certified": True}, {}),
        "fp_known": ({"direct_subsumptions": edge + [[C, B]]}, {}, base_or, {}, {}),
        "fp_frozen": ({"direct_subsumptions": edge + [[C, B]]}, {}, base_or, {}, {}),
        "elide": ({"unsatisfiable": [A]}, {},
                  {"consistent": True, "unsat": [A], "thing_equiv": [], "pairs": []}, {}, {}),
        "hang_known": ({"direct_subsumptions": edge}, {}, base_or, {}, {"classify": {"sleep": 40}}),
        "stale_issue": ({"direct_subsumptions": edge}, {}, base_or, {}, {}),
        "p_ok": ({"nonsimple_out_of_profile": 1, "completeness_guaranteed": False},
                 {"nonsimple_out_of_profile": 1}, None, P_ROW, {}),
        "p_nosig": ({"nonsimple_out_of_profile": 0, "completeness_guaranteed": False},
                    {"nonsimple_out_of_profile": 1}, None, P_ROW, {}),
        "p_hang": ({"nonsimple_out_of_profile": 1, "completeness_guaranteed": False},
                   {"nonsimple_out_of_profile": 1}, None, P_ROW, {"consistent": {"sleep": 40}}),
        # An error exit "ontology is inconsistent" is an answer on every surface.
        "cls_incons": ({"direct_subsumptions": edge}, {}, base_or, {}, {"classify": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "con_incons": ({"direct_subsumptions": edge}, {}, base_or, {}, {"consistent": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "real_incons": ({"direct_subsumptions": edge}, {}, base_or,
                        {"surfaces": ["classify", "consistent", "realize"]},
                        {"realize": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "q_incons": ({"direct_subsumptions": edge}, {}, base_or,
                     {"queries": [{"q": "sub", "sub": A, "sup": B, "holds": True}]},
                     {f"subclass-expr|<{A}>|<{B}>": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "pp_fp": ({"direct_subsumptions": edge}, {}, base_or,
                  {"surfaces": ["classify", "perpair", "consistent"]},
                  {"perpair": {"json": _cls_json(direct_subsumptions=edge + [[C, B]])}}),
        "pp_incons": ({"direct_subsumptions": edge}, {}, base_or,
                      {"surfaces": ["classify", "perpair", "consistent"]}, {"perpair": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "excl": ({"direct_subsumptions": edge}, {},
                 {"consistent": True, "unsat": [], "thing_equiv": [], "pairs": [[A, B], [A, C]]},
                 {"excluded": [f"pair|{A}|{C}"]}, {}),
        "realize_kb": ({"consistent": False}, {"consistent": False}, {"consistent": False},
                       {"surfaces": ["classify", "consistent", "realize"]},
                       {"realize": {"json": _real_json()}}),
        "cls_rc3": ({"completeness_guaranteed": False}, {}, base_or, {}, {"classify": {"rc": 3}}),
        "p_incons": ({"nonsimple_out_of_profile": 1, "completeness_guaranteed": False},
                     {"nonsimple_out_of_profile": 1}, None, P_ROW, {"consistent": {"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}}),
        "elide_pair": ({"direct_subsumptions": [[A, B]]}, {},
                       {"consistent": True, "unsat": [A], "thing_equiv": [], "pairs": []}, {}, {}),
        "te_skip": ({"direct_subsumptions": [[A, B], [C, B]]}, {},
                    {"consistent": True, "unsat": [], "thing_equiv": [B], "pairs": []}, {}, {}),
        "kb_unsig": ({"consistent": False}, {"consistent": True},
                     {"consistent": False}, {}, {}),
        "kb_trusted": ({"consistent": False}, {"consistent": True,
                                              "relies_on_trusted_consistency": True},
                       {"consistent": False}, {}, {}),
        "kb_fp": ({"consistent": False}, {"consistent": False}, base_or, {}, {}),
        "hang": ({"direct_subsumptions": edge}, {}, base_or, {}, {"classify": {"sleep": 40}}),
        "badexit": ({"direct_subsumptions": edge}, {}, base_or, {},
                    {"classify": {"rc": 2, "stdout": "", "stderr": "boom"}}),
        "nokey": ({"direct_subsumptions": edge}, {}, base_or, {}, {"drop_key": "dropped"}),
        "sha": ({"direct_subsumptions": edge}, {}, base_or, {"sha256": "0" * 64}, {}),
        "type_fp": ({"direct_subsumptions": edge}, {}, base_or,
                    {"types": {"urn:t#i": [A]}, "surfaces": ["classify", "consistent",
                                                            "realize"]},
                    {"realize": {"json": _real_json(individuals=[
                        {"iri": "urn:t#i", "types": [A, C], "direct_types": [A]}])}}),
        "type_miss_pruned": ({"direct_subsumptions": edge}, {}, base_or,
                             {"types": {"urn:t#i": [A, B]},
                              "surfaces": ["classify", "consistent", "realize"]},
                             {"realize": {"json": _real_json(witness_prune_active=True,
                                                             individuals=[
                                 {"iri": "urn:t#i", "types": [A], "direct_types": [A]}])}}),
        "q_sat_fp": ({"direct_subsumptions": edge}, {}, base_or,
                     {"queries": [{"q": "sat", "c": C, "unsat": False}]},
                     {f"sat-expr|<{C}>": {"json": _q_json(satisfiable=False)}}),
        "q_sub_miss": ({"direct_subsumptions": edge}, {}, base_or,
                       {"queries": [{"q": "sub", "sub": A, "sup": B, "holds": True}]},
                       {f"subclass-expr|<{A}>|<{B}>": {"json": _q_json(entailed=False)}}),
        "ph_unsig": ({"consistent": False}, {"consistent": False}, {"consistent": False}, {},
                     {"property-hierarchy": {"json": _ph_json()}}),
        "ph_undet": ({"consistent": False}, {"consistent": False}, {"consistent": False}, {},
                     {"property-hierarchy": {"json": _ph_json(consistency_undetermined=True)}}),
        "ph_fp": ({"direct_subsumptions": edge}, {}, base_or, {},
                  {"property-hierarchy": {"rc": 1, "stdout": "",
                                          "stderr": "Error: ontology is inconsistent"}}),
        "q_sub_unknown": ({"direct_subsumptions": edge}, {}, base_or,
                          {"queries": [{"q": "sub", "sub": A, "sup": B, "holds": True}]},
                          {f"subclass-expr|<{A}>|<{B}>": {
                              "rc": 3, "json": _q_json(entailed=False, no_verdict=True,
                                                       completeness_guaranteed=False)}}),
    }
    want = {
        "ok": [], "fp": ["FP"], "miss_unsig": ["MISS-unsignalled"],
        "miss_sig": ["MISS-signalled"], "miss_frozen": [], "lost_signal": ["lost-signal"],
        "stale": ["stale"], "decert": ["de-certified"], "fp_known": [],
        "fp_frozen": ["freeze-fp"], "elide": [], "elide_pair": ["MISS-unsignalled"],
        "te_skip": [], "cls_incons": ["FP"], "con_incons": ["FP"], "real_incons": ["FP"],
        "q_incons": ["FP"], "pp_fp": ["FP"], "pp_incons": ["FP"], "excl": [],
        "realize_kb": ["MISS-unsignalled"], "cls_rc3": ["MISS-signalled"],
        "p_incons": ["MISS-unsignalled"], "p_ok": [], "p_nosig": ["MISS-unsignalled"], "p_hang": ["error"],
        "hang_known": [], "stale_issue": [], "kb_unsig": ["MISS-unsignalled"],
        "kb_trusted": ["MISS-signalled"], "kb_fp": ["FP", "FP"], "hang": ["error"],
        "badexit": ["error"], "nokey": ["error"], "sha": ["error"], "type_fp": ["FP"],
        "type_miss_pruned": ["MISS-signalled"], "q_sat_fp": ["FP"],
        "q_sub_miss": ["MISS-unsignalled"], "q_sub_unknown": ["MISS-signalled"],
        "ph_unsig": ["MISS-unsignalled"], "ph_undet": ["MISS-signalled"], "ph_fp": ["FP"],
    }
    known = {
        ("miss_frozen", "classify", f"pair|{A}|{B}", "MISS"): ("freeze", ""),
        ("lost_signal", "classify", f"pair|{A}|{B}", "MISS"): ("freeze", ""),
        ("stale", "classify", f"pair|{A}|{C}", "MISS"): ("freeze", ""),
        ("hang_known", "classify", "-", "HANG"): ("#2", ""),
        # A HANG row covers a timeout only: a crash under it still fails.
        ("badexit", "classify", "-", "HANG"): ("#4", ""),
        ("stale_issue", "classify", f"pair|{A}|{C}", "MISS"): ("#3", ""),
        ("fp_known", "classify", f"pair|{C}|{B}", "FP"): ("#1", ""),
        ("fp_frozen", "classify", f"pair|{C}|{B}", "FP"): ("freeze", ""),
    }
    fails = 0
    with tempfile.TemporaryDirectory(prefix="net-selftest-") as d:
        d = Path(d)
        fake = d / "rustdl"
        fake.write_text(FAKE)
        fake.chmod(0o755)
        table, cases = {}, []
        for name, (ckw, kkw, orc_, extra, sc) in scen.items():
            f = d / f"{name}.ofn"
            f.write_text(f"Ontology(<urn:t:{name}>)\n")
            cj = _cls_json(**ckw)
            if "drop_key" in sc:
                del cj[sc.pop("drop_key")]
            # property-hierarchy answers as the oracle does unless a scenario scripts it.
            ph = ({"rc": 1, "stdout": "", "stderr": "Error: ontology is inconsistent"}
                  if orc_ is not None and not orc_["consistent"] else {"json": _ph_json()})
            entry = {"classify": {"json": cj}, "consistent": {"json": _con_json(**kkw)},
                     "property-hierarchy": sc.pop("property-hierarchy", ph)}
            for k, v in sc.items():
                entry[k] = {**entry.get(k, {}), **v}
            table[name] = entry
            case = {"id": name, "src": str(f), "sha256": hashlib.sha256(f.read_bytes())
                    .hexdigest(), "classes": [A, B, C], "oracle": orc_, "excluded": [],
                    "types": None, "surfaces": ["classify", "consistent"], "queries": []}
            case.update(extra)
            cases.append(case)
        (d / "fake.json").write_text(json.dumps(table))
        # Long enough for a Python start on a loaded host, short of the `hang` scenario's 40 s.
        saved, CALL_TIMEOUT = CALL_TIMEOUT, 20
        try:
            results = [check_case(c, str(fake), d, "full") for c in cases]
        finally:
            CALL_TIMEOUT = saved
        fl, wl, _ = judge(results, known, "full", {c["id"] for c in cases})
        for cid, needle in (("hang_known", "hang (known: #2)"),
                            ("stale_issue", "stale known row (MISS, #3)")):
            ok = any(w.startswith(cid + "\t") and needle in w for w in wl)
            fails += not ok
            print(f"{'ok  ' if ok else 'FAIL'} {cid} warns: {needle!r}")
        got = {c["id"]: [] for c in cases}
        for line in fl:
            f = line.split("\t")
            if f[2] in ("error", "de-certified"):
                tag = f[2]
            elif "stale known row" in f[3]:
                tag = "stale"
            elif "lost its signal" in f[3]:
                tag = "lost-signal"
            elif "cannot cover an FP" in f[3]:
                tag = "freeze-fp"
            else:
                tag = f[3].split(" ")[0]
            got[f[0]].append(tag)
        for cid, w in want.items():
            g = sorted(got[cid])
            ok = g == sorted(w)
            fails += not ok
            print(f"{'ok  ' if ok else 'FAIL'} {cid}: got {g}, want {sorted(w)}")
        # Both runs prove which one they are: the options reach every call, and an answer that
        # does not match is an error, on each surface and for each key.
        def early(cid, on, **script):
            table[cid] = {**table["ok"], **script}
            (d / "fake.json").write_text(json.dumps(table))
            case = next(c for c in cases if c["id"] == "ok")
            f = d / f"{cid}.ofn"
            f.write_text((d / "ok.ofn").read_text())
            rows = check_case({**case, "id": cid, "src": str(f)}, str(fake), d, "full", on).rows
            return sorted((s, det.split(" ")[2]) for s, _, o, det in rows if o == "error")
        cls, con = table["ok"]["classify"], table["ok"]["consistent"]
        cut, model, unread = EARLY_KEYS
        for name, got_, want_ in (
                ("early answers on", early("e_on", True), []),
                ("early answers off", early("e_off", False), []),
                ("on, but the model is off", early("e1", True, classify={**cls, "drop": [model]}),
                 [("classify", model)]),
                ("on, but all axioms are kept",
                 early("e6", True, classify={**cls, "drop": [unread]}), [("classify", unread)]),
                ("on, but inverse roles are off",
                 early("e2", True, consistent={**con, "drop": [cut]}), [("consistent", cut)]),
                ("off, but the model is on",
                 early("e3", False, classify={**cls, "force": {model: {}}}),
                 [("classify", model)]),
                ("off, but axioms may be left out",
                 early("e7", False, classify={**cls, "force": {unread: {}}}),
                 [("classify", unread)]),
                ("off, but inverse roles are on",
                 early("e4", False, consistent={**con, "force": {cut: {}}}),
                 [("consistent", cut)]),
                ("on, and a query has them too",
                 early("e5", True, **{"property-hierarchy": {"json": {**_ph_json(), cut: {}}}}),
                 [("prophier", cut)])):
            ok = got_ == want_
            fails += not ok
            print(f"{'ok  ' if ok else 'FAIL'} {name}: got {got_}, want {want_}")
        OWN_TIMEOUT["hang", "classify"] = 1
        hang = next(c for c in cases if c["id"] == "hang")
        rows = check_case(hang, str(fake), d, "full").rows
        del OWN_TIMEOUT["hang", "classify"]
        ok = ("classify", "-", "error", "timeout after 1s (hang)") in rows
        fails += not ok
        print(f"{'ok  ' if ok else 'FAIL'} a call can have its own limit: got {rows}")
        # defaults mode reports FPs, plus tier P's input-derived signal
        res = [check_case(c, str(fake), d, "defaults") for c in cases if c["id"] in
               ("miss_unsig", "fp", "p_nosig")]
        outs = sorted(o for r in res for _, _, o, _ in r.rows)
        ok = outs == ["FP", "MISS-unsignalled"]
        fails += not ok
        print(f"{'ok  ' if ok else 'FAIL'} defaults mode reports FPs and tier P: got {outs}")
        # known.tsv round trip: write_known keeps `#N` rows that occur, freezes signalled
        # misses, and read_known reads back exactly that.
        sub = [r for r in results if r.case in ("miss_sig", "fp_known", "hang_known")]
        kp = d / "known-rt.tsv"
        with contextlib.redirect_stdout(io.StringIO()):
            rc = write_known(sub, known, kp)
        back = read_known(kp) if rc == 0 else {}
        want_rt = {("miss_sig", "classify", f"pair|{A}|{B}", "MISS"): "freeze",
                   ("fp_known", "classify", f"pair|{C}|{B}", "FP"): "#1",
                   ("hang_known", "classify", "-", "HANG"): "#2"}
        ok = rc == 0 and {k: v[0] for k, v in back.items()} == want_rt
        fails += not ok
        print(f"{'ok  ' if ok else 'FAIL'} write_known / read_known round trip")
        # Tier H: a single-oracle fixture certified complete on this run is not frozen; the
        # same fixture with two oracles is (the control: the freeze fires at all).
        ok_res = [r for r in results if r.case == "ok"]
        okc = next(c for c in cases if c["id"] == "ok")
        two = frozen_certified(ok_res, [okc])
        one = frozen_certified(ok_res, [{**okc, "oracle_policy": "hermit-only"}])
        ok = (two, one) == (["ok"], [])
        fails += not ok
        print(f"{'ok  ' if ok else 'FAIL'} a hermit-only fixture is never frozen as certified: "
              f"two oracles {two}, one {one}")
        # main()'s guards: each must refuse to run (exit non-zero), never check nothing.
        dd = d / "data"
        dd.mkdir()
        (dd / "expected.jsonl").write_text(json.dumps(cases[0]) + "\n")
        def main_rc(*extra, known_text=None, expected=None, cert_text=None):
            if known_text is not None:
                (dd / "known.tsv").write_text(known_text)
            if cert_text is not None:
                (dd / "certified.txt").write_text(cert_text)
            if expected is not None:
                (dd / "expected.jsonl").write_text(expected)
            p = subprocess.run([sys.executable, __file__, "--bin", str(fake), "--real-dir",
                                str(d), "--data", str(dd), *extra],
                               capture_output=True, text=True, timeout=120)
            return p.returncode, p.stderr
        for name, (rc_, err), needle in (
                ("--only an unknown id", main_rc("--only", "nosuch"), "no such fixture"),
                ("--write-known with --only", main_rc("--write-known", "--only", cases[0]["id"]),
                 "needs a full-mode run"),
                ("--write-known with the early answers off",
                 main_rc("--write-known", "--early-answers", "off"), "needs a full-mode run"),
                ("orphan known.tsv row",
                 main_rc(known_text="nosuch\tclassify\t-\tHANG\t#9\n"), "not in expected"),
                ("unknown oracle_policy",
                 main_rc(known_text="", expected=json.dumps({**cases[0], "oracle_policy": "x"})
                         + "\n"), "unknown oracle_policy"),
                ("certified.txt names a hermit-only fixture",
                 main_rc(expected=json.dumps({**cases[0], "oracle_policy": "hermit-only"}) + "\n",
                         cert_text=cases[0]["id"] + "\n"), "single-oracle"),
                ("no fixtures", main_rc(known_text="", expected="", cert_text=""),
                 "no fixtures")):
            ok = rc_ != 0 and needle in err
            fails += not ok
            print(f"{'ok  ' if ok else 'FAIL'} main refuses: {name} (exit {rc_})")
    print(f"soundness-net self-test: {'all ok' if not fails else f'{fails} FAILED'}")
    return 1 if fails else 0


def main():
    if "--self-test" in sys.argv:
        return self_test()
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--bin", required=True)
    ap.add_argument("--real-dir", required=True)
    ap.add_argument("--data", default=str(DATA))
    ap.add_argument("--jobs", type=int, default=4)
    ap.add_argument("--mode", choices=("full", "defaults"), default="full")
    ap.add_argument("--early-answers", choices=("on", "off"), default="on")
    ap.add_argument("--verdicts")
    ap.add_argument("--only", nargs="*")
    ap.add_argument("--write-known", action="store_true")
    a = ap.parse_args()
    data = Path(a.data)
    cases = [json.loads(x) for x in (data / "expected.jsonl").read_text().splitlines() if x]
    all_ids = {c["id"] for c in cases}
    if a.only:
        unknown = sorted(set(a.only) - all_ids)
        if unknown:
            raise SystemExit(f"--only: no such fixture: {' '.join(unknown)}")
        cases = [c for c in cases if c["id"] in set(a.only)]
    early = a.early_answers == "on"
    if a.write_known and (a.only or a.mode != "full" or not early):
        raise SystemExit("--write-known needs a full-mode run over every fixture, with the early "
                         "answers on")
    if not cases:
        raise SystemExit(f"{data / 'expected.jsonl'}: no fixtures: nothing would be checked")
    # The freeze: fixtures whose classify was certified complete when known.tsv was written.
    # Losing the certificate later is a de-certification (FAIL), not a new signalled miss.
    cert_file = data / "certified.txt"
    frozen = (set(cert_file.read_text().split()) if cert_file.exists() else set())
    bad_policy = sorted(c["id"] for c in cases if c.get("oracle_policy") not in ORACLE_POLICIES)
    if bad_policy:
        raise SystemExit(f"unknown oracle_policy on: {' '.join(bad_policy[:10])}")
    single = sorted(c["id"] for c in cases if c["id"] in frozen and not certifiable(c))
    if single:
        raise SystemExit(f"certified.txt names single-oracle fixtures: {' '.join(single[:10])}")
    for c in cases:
        c["certified"] = c["id"] in frozen
    known = read_known(data / "known.tsv")
    # A known or certified row for a fixture that is not in expected.jsonl means the two files
    # drifted apart (or expected.jsonl was truncated): fail rather than check less.
    orphans = sorted({k[0] for k in known} - all_ids) + sorted(frozen - all_ids)
    if orphans:
        raise SystemExit(f"known.tsv / certified.txt name fixtures not in expected.jsonl: "
                         f"{' '.join(orphans[:10])}")
    with ThreadPoolExecutor(max_workers=a.jobs) as ex:
        results = list(ex.map(lambda c: check_case(c, a.bin, a.real_dir, a.mode, early), cases))
    if a.verdicts:
        Path(a.verdicts).write_text("".join(
            line + "\n" for r in sorted(results, key=lambda r: r.case) for line in
            r.verdict + [f"{r.case}\t{s}\t{i}\t{o}" for s, i, o, _ in sorted(r.rows)]))
    if a.write_known:
        rc = write_known(results, known, data / "known.tsv")
        if rc == 0:  # both files or neither
            cert = frozen_certified(results, cases)
            cert_file.write_text("".join(x + "\n" for x in cert))
            print(f"wrote {cert_file}: {len(cert)} fixtures frozen as certified")
        return rc
    fails, warns, counts = judge(results, known, a.mode, {c["id"] for c in cases})
    certified = sum(1 for c in cases if c.get("certified"))
    summary = [f"soundness-net ({a.mode}{'' if early else ', early answers off'}): {len(cases)} fixtures, "
               f"{sum(len(c['surfaces']) + len(c.get('queries', [])) for c in cases)} "
               f"surface runs; {certified} frozen as certified",
               f"FP {counts['FP']}, MISS signalled {counts['MISS-signalled']}, "
               f"MISS unsignalled {counts['MISS-unsignalled']}, covered by known.tsv "
               f"{counts['known']}",
               f"FAIL {len(fails)}, warnings {len(warns)}",
               "Green means: nothing in this fixture set got worse. It is not a proof of FP=0."]
    for w in warns:
        print("warning: " + w)
    for f in fails:
        print("FAIL: " + f)
    print("\n".join(summary))
    step = os.environ.get("GITHUB_STEP_SUMMARY")
    if step:
        with open(step, "a") as fh:
            fh.write("### " + summary[0] + "\n\n" + "\n".join(f"- {s}" for s in summary[1:])
                     + "\n" + "".join(f"- FAIL `{f}`\n" for f in fails[:50]))
    return 1 if fails else 0


if __name__ == "__main__":
    sys.exit(main())
