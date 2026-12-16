#!/usr/bin/env python3
"""Generated-ontology oracle net (#363 step 3): run rustdl on generated cases and score
it against the Konclude ∩ HermiT agreement oracle.

  run.py gen     --seed S --n N --cases DIR [--profile P]
  run.py run     --cases DIR --bin BIN --tag TAG --out DIR [--env K=V ...]
                 [--first N] [--cores 92,93,94] [--oracle-cache DIR]
  run.py report  --out DIR --tag TAG
  run.py detect  --out DIR --control TAG --mutant TAG [--first N]
  run.py --self-test

Arms (30 s cap each, one call per arm per case):
  classify --json, classify --saturation-only --json, consistent --json; with --realize
  also realize --json and realize --saturation-only --json (role-polarity fuzz).

With --realize the PEERS classify an augmented copy that adds `N_x ≡ {x}` for each named
individual x (fresh names: a conservative extension), so `x : C` iff `N_x ⊑ C`; rustdl
always runs on the original file (nominals would switch rustdl's nominal gates on).
Agreement is computed separately on the original classes (the classify / consistent
arms) and on the `N_x` rows (the realize arms), so a disagreement on one projection
does not unscore the other. `realize` exits 1 on an inconsistent KB: that is read as a
verdict, not an arm failure.

Scoring (plan v2 §3). FP kinds are findings whatever `incomplete` says:
  pair-FP, unsat-FP, consistency-FP, satonly-FP.
MISSED kinds are split by rustdl's own guarantee:
  MISSED-guaranteed (`completeness_guaranteed: true`): a finding;
  MISSED-exposed (otherwise): a declared limitation, reported, not a finding.
Consistency MISSED: on classify's `consistent` field it is a pre-check tier,
informational only; on `consistent --json` it is a finding only when `incomplete`,
`relies_on_trusted_consistency`, `universal_role_ordinary` (#543) and `data_case_split_risk`
(#589), each a declared reason a negative answer may be wrong, are false, `wedge_clauses_refused` is 0 and nothing was
dropped. If the oracle says inconsistent, only consistency is scored.

Case buckets, exclusive, in this order: invalid, peer-fail, peer-disagree,
rustdl-fail, finding, exposed, clean.
"""
import argparse
import functools
import json
import os
import re
import resource
import subprocess
import sys
from collections import Counter
from concurrent import futures
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
sys.path.insert(0, str(HERE.parent))
import gen  # noqa: E402
import oracle as orc  # noqa: E402
from owl_readers import THING, closure  # noqa: E402

RUSTDL_CAP = int(os.environ.get("GEN_RUSTDL_CAP", "30"))
ARMS = {
    "classify": ["classify", "--json"],
    "satonly": ["classify", "--saturation-only", "--json"],
    "consistent": ["consistent", "--json"],
}
REALIZE_ARMS = {
    "realize": ["realize", "--json"],
    "realize_satonly": ["realize", "--saturation-only", "--json"],
}
ALL_ARMS = {**ARMS, **REALIZE_ARMS}
FP_KINDS = ("pair-FP", "unsat-FP", "consistency-FP", "satonly-FP", "type-FP",
            "satonly-type-FP", "sat-FP")
# `--sat`: the per-query surface (`rustdl sat FILE C` for every declared class), which the
# classify arms do not exercise: it reaches the main tableau's rules (e.g. apply_max) on
# paths classify answers elsewhere. One call per class, each under RUSTDL_CAP.
SAT_ARM = "sat"
INCONSISTENT_ERR = "ontology is inconsistent"


# `--order` (#363 after #570 / #630): the arms rerun with the wedge's nominal-first order
# off, and classify once more on the default (the A/A noise floor). Reordering must not
# change an answer; `order_law` compares the definite ones.
GF0 = {"RUSTDL_WEDGE_NOMINAL_GEN_FIRST": "0"}
ORDER_ARMS = {"classify_gf0": ("classify", GF0), "consistent_gf0": ("consistent", GF0),
              "realize_gf0": ("realize", GF0), "sat_gf0": (SAT_ARM, GF0),
              "classify_aa": ("classify", {})}


def arms_for(realize, sat=False, order=False):
    arms = dict(ALL_ARMS) if realize else dict(ARMS)
    if sat:
        arms[SAT_ARM] = None
    if order:
        for name, (base, _env) in ORDER_ARMS.items():
            if (base in arms) or (base == SAT_ARM and sat):
                arms[name] = None
    return arms


def run_sat_arm(binary, path, env):
    """{"status": "ok", "json": {"answers": {C: sat|unsat|unknown|timeout|fail}}}."""
    e = {**os.environ, **env}
    answers = {}
    hung = False
    for c in sorted(orc.declared_classes(Path(path).read_text())):
        if hung:
            # After a capped call, the rest are skipped (as perquery's after-hang): a
            # hanging binary would otherwise cost classes × RUSTDL_CAP per case.
            answers[c] = "skipped-after-hang"
            continue
        try:
            p = subprocess.run([binary, "sat", str(path), c], capture_output=True, text=True,
                               timeout=RUSTDL_CAP, env=e, preexec_fn=_limit)
        except subprocess.TimeoutExpired:
            answers[c] = "timeout"
            hung = True
            continue
        first = (p.stdout.strip().splitlines() or [""])[0]
        if first in ("sat", "unsat", "unknown"):
            answers[c] = first
        elif p.returncode == 1 and INCONSISTENT_ERR in p.stderr:
            answers[c] = "inconsistent"  # `sat` refuses an inconsistent KB: a verdict
        else:
            answers[c] = "fail"
    return {"status": "ok", "json": {"answers": answers}}


def score_sat(oracle_ans, arm):
    """`sat` per class. An `unsat` the oracle refutes is a finding (`sat-FP`); a `sat` on a
    class the oracle calls unsat (or on any class of an inconsistent KB) is exposed only
    (the per-query surface claims no completeness). Give-ups are never scored."""
    out = []
    j = arm.get("json") if arm and arm.get("status") == "ok" else None
    if j is None:
        return out
    o_unsat = None if not oracle_ans["consistent"] else set(oracle_ans["unsat"])
    if o_unsat is not None and "inconsistent" in j["answers"].values():
        out.append({"kind": "consistency-FP", "tier": "finding", "witness": "KB", "arm": SAT_ARM})
    for c, a in sorted(j["answers"].items()):
        if a == "unsat" and o_unsat is not None and c not in o_unsat:
            out.append({"kind": "sat-FP", "tier": "finding", "witness": c, "arm": SAT_ARM})
        elif a == "sat" and (o_unsat is None or c in o_unsat):
            out.append({"kind": "sat-MISSED", "tier": "exposed", "witness": c, "arm": SAT_ARM})
    return out


# ------------------------------------------------------------------ rustdl
def _limit():
    resource.setrlimit(resource.RLIMIT_AS, (8_000_000_000, 8_000_000_000))


def run_arm(binary, arm, path, env):
    if arm in ORDER_ARMS:
        base, extra = ORDER_ARMS[arm]
        return run_arm(binary, base, path, {**env, **extra})
    if arm == SAT_ARM:
        return run_sat_arm(binary, path, env)
    e = {**os.environ, **env}
    try:
        p = subprocess.run([binary, *ALL_ARMS[arm], str(path)], capture_output=True,
                           text=True, timeout=RUSTDL_CAP, env=e, preexec_fn=_limit)
    except subprocess.TimeoutExpired:
        return {"status": "timeout"}
    try:
        return {"status": "ok", "rc": p.returncode, "json": json.loads(p.stdout)}
    except json.JSONDecodeError:
        if arm in REALIZE_ARMS and p.returncode == 1 and INCONSISTENT_ERR in p.stderr:
            # realize refuses an inconsistent KB: a verdict, scored as such.
            return {"status": "ok", "rc": 1, "json": {"consistent": False}}
        return {"status": "fail", "rc": p.returncode, "stderr": p.stderr[-400:]}


def hierarchy_of(j, classes):
    """(unsat, thing_equiv, closure) from a classify --json, restricted to `classes`."""
    unsat = set(j.get("unsatisfiable", [])) & classes
    thing_equiv = set()
    groups = []
    for g in j.get("equivalent_groups", []):
        if THING in g:
            thing_equiv |= set(g) - {THING}
        else:
            groups.append(g)
    edges = [tuple(e) for e in j.get("direct_subsumptions", [])]
    for s, t in edges:
        if s == THING:
            thing_equiv.add(t)
    clo = {(s, t) for s, t in closure(edges, groups) if s in classes and t in classes}
    return unsat, thing_equiv & classes, clo


# ------------------------------------------------------------------ realize oracle
_IND = re.compile(r"Declaration\(\s*NamedIndividual\(\s*:(\w+)\s*\)\s*\)")
_BASE = re.compile(r"Prefix\(\s*:\s*=\s*<([^>]*)>\s*\)")


def augment(text):
    """(augmented text, {N_x IRI: x IRI}): `N__x ≡ {x}` for each declared individual."""
    m = _BASE.search(text)
    assert m, "augment expects a `Prefix(:=<...>)` file (the generator's form)"
    base = m.group(1)
    inds = _IND.findall(text)
    assert len(inds) == text.count("Declaration(NamedIndividual("), \
        "augment reads `:name` individual declarations only"
    lines = text.rstrip("\n").splitlines()
    assert lines[-1].strip() == ")", "expects a closing ')'"
    add = []
    for x in inds:
        add += [f"Declaration(Class(:N__{x}))", f"EquivalentClasses(:N__{x} ObjectOneOf(:{x}))"]
    return ("\n".join(lines[:-1] + add + [")"]) + "\n",
            {f"{base}N__{x}": f"{base}{x}" for x in inds})


def restrict(peer, keep):
    """A peer answer restricted to the classes in `keep`."""
    if peer.get("status") != "ok" or not peer.get("consistent"):
        return peer
    return {**peer, "unsat": sorted(set(peer["unsat"]) & keep),
            "thing_equiv": sorted(set(peer["thing_equiv"]) & keep),
            "pairs": sorted([a, b] for a, b in peer["pairs"] if a in keep and b in keep)}


def peer_types(peer, classes, nmap):
    """{x: sorted named types} from a consistent peer answer on the augmented file.

    x : C iff N_x ⊑ C. The peers' pair sets carry equivalences both ways and omit
    nothing for N_x (a consistent KB never makes N_x unsat). A Thing-equivalent C is a
    type of every x. If N_x is itself Thing-equivalent (the domain is {x}), x : C iff
    ⊤ ⊑ C, so its types are exactly the Thing-equivalent classes."""
    te = set(peer["thing_equiv"])
    pairs = {tuple(q) for q in peer["pairs"]}
    out = {}
    for n, x in nmap.items():
        if n in te:
            out[x] = sorted(te & classes)
        else:
            out[x] = sorted(c for c in classes if c in te or (n, c) in pairs)
    return out


def project(ora, classes, nmap):
    """Split an augmented-file oracle record into the classify projection (original
    classes) and the types projection (the N_x rows), each with its own agreement."""
    k, h = ora["konclude"], ora["hermit"]
    rec = {"sha256": ora["sha256"], "verdict": ora["verdict"], "kinds": ora["kinds"],
           "answer": None, "konclude": k, "hermit": h, "types": {"verdict": "n/a"}}
    if ora.get("oracle_policy"):
        rec["oracle_policy"] = ora["oracle_policy"]
    if ora["verdict"] in ("invalid", "peer-fail"):
        return rec
    kr, hr = restrict(k, classes), restrict(h, classes)
    verdict, kinds, ans = orc.agree(kr, hr)
    rec.update(verdict=verdict, kinds=kinds, answer=ans, konclude=kr, hermit=hr)
    if verdict == "agree" and ans["consistent"]:
        kt, ht = peer_types(k, classes, nmap), peer_types(h, classes, nmap)
        if kt == ht:
            rec["types"] = {"verdict": "agree", "types": kt}
        else:
            rec["types"] = {"verdict": "peer-disagree",
                            "individuals": sorted(x for x in kt if kt[x] != ht.get(x))}
    return rec


def oracle_for(path, text, cache, realize, aug_dir):
    """The oracle record for one case: plain, or projected from the augmented file."""
    if not realize:
        return orc.oracle(path, cache)
    aug, nmap = augment(text)
    ap = Path(aug_dir) / f"{orc.sha(aug)[:20]}.ofn"
    if not ap.exists():
        ap.parent.mkdir(parents=True, exist_ok=True)
        ap.write_text(aug)
    return project(orc.oracle(ap, cache), orc.declared_classes(text), nmap)


def score_types(types_rec, consistent, classes, arms):
    """Findings of the realize arms. FPs are findings; a missed type is exposed only
    (realize claims no completeness)."""
    out = []

    def add(kind, tier, witness, arm):
        out.append({"kind": kind, "tier": tier, "witness": witness, "arm": arm})

    for arm, fp_kind in (("realize", "type-FP"), ("realize_satonly", "satonly-type-FP")):
        a = arms.get(arm, {})
        j = a.get("json") if a.get("status") == "ok" else None
        if j is None:
            continue
        if not consistent:
            if j.get("consistent", True) and arm == "realize":
                add("consistency-MISSED", "exposed", "KB", arm)
            continue
        if j.get("consistent") is False:
            add("consistency-FP", "finding", "KB", arm)
            continue
        if types_rec.get("verdict") != "agree":
            continue
        o = types_rec["types"]
        for ind in j.get("individuals", []):
            x = ind["iri"]
            if x not in o:
                continue
            got = set(ind.get("types", [])) & classes
            for c in sorted(got - set(o[x])):
                add(fp_kind, "finding", f"{x}|{c}", arm)
            if arm == "realize":
                for c in sorted(set(o[x]) - got):
                    add("type-MISSED", "exposed", f"{x}|{c}", arm)
    return out


# ------------------------------------------------------------------ scoring
def score(oracle_ans, classes, arms):
    """Findings for one case: [{kind, tier, witness, arm}].

    tier: "finding" | "exposed" | "pre-check". `arms` maps arm -> run_arm record."""
    out = []

    def add(kind, tier, witness, arm):
        out.append({"kind": kind, "tier": tier, "witness": witness, "arm": arm})

    cls = arms.get("classify", {})
    sat = arms.get("satonly", {})
    con = arms.get("consistent", {})
    cj = cls.get("json") if cls.get("status") == "ok" else None
    sj = sat.get("json") if sat.get("status") == "ok" else None
    kj = con.get("json") if con.get("status") == "ok" else None

    if not oracle_ans["consistent"]:
        # Every class is unsat and every pair entailed: score consistency only.
        if cj is not None and cj.get("consistent"):
            add("consistency-MISSED", "pre-check", "KB", "classify")
        if kj is not None and kj.get("consistent"):
            # #543 / #589: `universal_role_ordinary` and `data_case_split_risk` declare
            # that a negative answer (here "consistent") may be wrong, so a miss under
            # either is exposed, not a finding.
            gated = (not kj.get("incomplete") and not kj.get("relies_on_trusted_consistency")
                     and not kj.get("wedge_clauses_refused") and not kj.get("dropped")
                     and not kj.get("universal_role_ordinary")
                     and not kj.get("data_case_split_risk") and not collapsed(kj))
            add("consistency-MISSED", "finding" if gated else "exposed", "KB", "consistent")
        return out

    o_unsat, o_te = set(oracle_ans["unsat"]), set(oracle_ans["thing_equiv"])
    o_pairs = {tuple(p) for p in oracle_ans["pairs"]}

    if kj is not None and not kj.get("consistent"):
        add("consistency-FP", "finding", "KB", "consistent")

    for arm, j, fp_kind in (("classify", cj, None), ("satonly", sj, "satonly-FP")):
        if j is None:
            continue
        if not j.get("consistent"):
            add(fp_kind or "consistency-FP", "finding", "KB", arm)
            continue
        r_unsat, r_te, r_clo = hierarchy_of(j, classes)
        for c in sorted(r_unsat - o_unsat):
            add(fp_kind or "unsat-FP", "finding", c, arm)
        for c in sorted(r_te - o_te):
            add(fp_kind or "pair-FP", "finding", f"{THING}|{c}", arm)
        excl = o_unsat | r_unsat | o_te | r_te
        r_cmp = {(s, t) for s, t in r_clo if s not in excl and t not in excl}
        o_cmp = {(s, t) for s, t in o_pairs if s not in excl and t not in excl}
        for s, t in sorted(r_cmp - o_cmp):
            add(fp_kind or "pair-FP", "finding", f"{s}|{t}", arm)
        if arm != "classify":
            continue  # saturation-only is a documented under-approximation: no MISSED
        # #538: rustdl reads n-ary operands as a set (`collapsed_operands`), the peers as a
        # list, so `DisjointClasses(:C :C)` makes C unsat for them only: declared, exposed.
        tier = ("finding" if j.get("completeness_guaranteed") and not collapsed(j)
                else "exposed")
        for c in sorted(o_unsat - r_unsat):
            add("unsat-MISSED", tier, c, arm)
        for s, t in sorted(o_cmp - r_cmp):
            add("pair-MISSED", tier, f"{s}|{t}", arm)
    return out


NS_GEN = "http://gen.rustdl/o#"
MOTIF_TOKEN = re.compile(r":(?:P|Q|A|B|N|E|F|m|m1|m2|p|na|nb|nd|ne|nr|ns|nt|nt1|nu)\b")
MOTIF_WITNESSES = tuple(NS_GEN + x for x in ("P", "Q", "A", "B"))
_ZERO_FACET = re.compile(
    r'xsd:minInclusive "-?0(?:\.0*)?"\^\^xsd:(?:double|float) '
    r'xsd:maxInclusive "-?0(?:\.0*)?"\^\^xsd:(?:double|float)')
_BOUND = re.compile(r'xsd:(?:min|max)\w+ "[^"]*"\^\^xsd:\w+')
_NEG_ZERO = re.compile(r'"-0(?:\.0*)?"\^\^xsd:(?:double|float)')


class _ZeroSplit:
    """#640's gate condition: a `-0` VALUE (hasValue, an enumeration, an assertion) or the
    degenerate facet `[0, 0]`. A `-0` facet BOUND is not one: facets compare by
    equality, and #640 writes their bounds as +0 (the first cut of this pattern matched
    bounds too and read three correctly certified cases as conflicts)."""

    @staticmethod
    def search(text):
        return bool(_ZERO_FACET.search(text) or _NEG_ZERO.search(_BOUND.sub("", text)))


ZERO_SPLIT = _ZeroSplit()


def zero_motif(motif):
    """(shape, variant, spec consequence) of a spec-scored motif header, else None:
    data_zero's `z_<shape>/<var>/...` (ZERO_SPEC) and data_count's
    `c_<shape>/<form>/<var>` (`gen.count_spec`)."""
    if not motif:
        return None
    if motif.startswith("z_"):
        shape, var = motif.split("/")[:2]
        return shape, var, gen.ZERO_SPEC[shape]
    if motif.startswith("c_"):
        shape, form, var = motif.split("/")[:3]
        return shape, var, gen.count_spec(shape, None if form == "-" else form)
    if motif.startswith("n_"):
        shape, form, var = motif.split("/")[:3]
        return shape, var, gen.nom_spec(shape, None if form == "-" else form)
    return None


def count_form(motif):
    """data_count's form field (None for `-`), else None."""
    if not motif or not motif.startswith("c_"):
        return None
    form = motif.split("/")[1]
    return None if form == "-" else form


def spec_derived(spec, j, classes):
    """Does a classify / --saturation-only JSON derive the spec consequence? (None: no
    answer.) An inconsistent KB entails everything."""
    if j is None:
        return None
    # Only an explicit `consistent: false` is an inconsistency: an absent or null field
    # is not (fail closed, as `recheck_counts`; #646 manager review).
    if j.get("consistent") is False:
        return True
    if spec == "inconsistent":
        return False
    P, Q = NS_GEN + "P", NS_GEN + "Q"
    r_unsat, _r_te, r_clo = hierarchy_of(j, classes | {P, Q})
    if spec == "P unsat":
        return P in r_unsat
    return P in r_unsat or (P, Q) in r_clo


def recheck_counts(arm_result):
    """The motif-free recheck's verdict for a `ctl` spec-FP that comes from an inconsistent
    KB: the spec-FP counts unless the recheck explicitly says `consistent: false` (the
    random part alone is inconsistent). A failed, timed-out or malformed recheck, or an
    absent or null field, counts it (fail closed; #646 reviews)."""
    j = arm_result.get("json") if arm_result.get("status") == "ok" else None
    return not (j is not None and j.get("consistent") is False)


def score_spec(motif, arms, classes, recheck):
    """The data_zero spec stream (#363 after #590): the planted consequence, judged by OWL 2
    §4.2 (values by identity, facets by equality), not by the peers, who depart from it.
    `ent` carries it, `ctl` does not (P, Q and m are fresh). Every arm that answers it is
    judged: classify and --saturation-only (the consequence itself), consistent and
    realize (inconsistency only), sat (P unsat, or inconsistency).

    A `ctl` consequence rustdl derives is a spec-FP; when it comes from an inconsistent
    KB, `recheck()` (the case without its motif axioms) must be consistent for it to count
    (`recheck` fails closed: an unanswered recheck counts it). An `ent` consequence it
    misses is a spec-MISSED: a finding only if certified (classify's
    `completeness_guaranteed`, or the `consistent --json` gate), else exposed.

    Returns (findings, judged): `judged` is the set of (arm, witness) the stream decided,
    witness in the normal scorer's form (`P|Q` IRIs, the P IRI, or `KB`)."""
    shape, var, spec = zero_motif(motif)
    P, Q = NS_GEN + "P", NS_GEN + "Q"
    witness = {"P ⊑ Q": f"{P}|{Q}", "P unsat": P, "inconsistent": "KB"}[spec]
    out, judged = [], set()

    def j_of(arm):
        a = arms.get(arm) or {}
        return a.get("json") if a.get("status") == "ok" else None

    def derived(arm):
        j = j_of(arm)
        if j is None:
            return None, None
        if arm in ("classify", "satonly"):
            return spec_derived(spec, j, classes), j.get("consistent")
        if arm in ("consistent", "realize"):
            # realize's JSON carries `consistent` only when run_arm synthesises a refusal
            # (absent means consistent, as score_types reads it).
            c = j.get("consistent", True) if arm == "realize" else j.get("consistent")
            if c is None:
                return None, None
            if spec != "inconsistent" and c:
                return None, True   # these arms answer only consistency
            return not c, c
        if arm == SAT_ARM:
            ans = j.get("answers") or {}
            if any(x == "inconsistent" for x in ans.values()):
                return True, False
            if spec == "P unsat" and P in ans and ans[P] in ("sat", "unsat"):
                return ans[P] == "unsat", True
            if spec == "inconsistent" and ans:
                return False, True
            return None, True
        return None, None

    for arm in ("classify", "satonly", "consistent", "realize", SAT_ARM):
        d, consistent = derived(arm)
        if d is None:
            continue
        w = "KB" if (consistent is False and spec != "inconsistent" and arm not in
                     ("classify", "satonly", SAT_ARM)) else witness
        judged.add((arm, witness))
        if var == "ctl":
            if d and (consistent or recheck()):
                out.append({"kind": "spec-FP", "tier": "finding", "witness": w, "arm": arm,
                            "motif": motif})
        elif d is False and arm != "satonly":
            # --saturation-only is a documented under-approximation: its misses are not
            # scored (as in `score`).
            tier = "exposed"
            if arm == "classify" and spec != "inconsistent":
                tier = "finding" if j_of(arm).get("completeness_guaranteed") else "exposed"
            if arm == "consistent" and spec == "inconsistent":
                kj = j_of(arm)
                tier = "finding" if not (
                    kj.get("incomplete") or kj.get("relies_on_trusted_consistency")
                    or kj.get("dropped") or kj.get("data_case_split_risk")) else "exposed"
            out.append({"kind": "spec-MISSED", "tier": tier, "witness": witness, "arm": arm,
                        "motif": motif})
    return out, judged


def spec_owned(f, judged, motif, peers_consistent):
    """A normal finding the spec stream replaces (#646 review: exactly, not by substring):
    its (arm, witness) is one the stream judged, and both peers call the KB consistent,
    so an inconsistent random part is never masked. The KB is owned only for an `ent`
    KB-level motif (the peers' agreed `consistent` on double `Functional` with both
    zeros, which §4.2 contradicts); a `ctl` case's KB stays with the peers."""
    if not peers_consistent or (f["arm"], f["witness"]) not in judged:
        return False
    # data_count: HermiT follows the spec on counting, so a peer-scored FP is never
    # owned (a wrong label must not hide a real rustdl FP; #363 plan review).
    if motif.startswith("c_") and "FP" in f["kind"]:
        return False
    if f["witness"] == "KB":
        _shape, var, spec = zero_motif(motif)
        return var == "ent" and spec == "inconsistent"
    return True


def tag_known(rec, motif):
    """data_count: a MISS on the motif's own witness (P, Q, A, B or the KB), on an arm
    where `gen.count_known` documents the residual, gets `known: #NNN`. The tier is kept,
    so a promotion stays visible to `detect`; a false positive is never tagged."""
    shape = motif.split("/")[0]
    kn = gen.count_known(shape, count_form(motif))
    if kn is None:
        return
    issue, arms = kn
    _shape, var, spec = zero_motif(motif)
    if var != "ent":
        return   # a `ctl` motif carries no residual: its misses are the random part's
    # An `ent` inconsistency motif makes every class unsat, so on its listed arms every
    # miss (per-class sat/unsat misses included) follows from the one known KB miss. A
    # TBox motif's residual is a miss on motif classes only: a witness made of P, Q, A,
    # B (pairs between them, or one of them), never the KB and never a random class
    # (#654 review: the old rule tagged random-part misses too).
    kb_level = spec == "inconsistent"

    def motif_only(w):
        return w != "KB" and all(x in MOTIF_WITNESSES for x in w.split("|"))
    for f in rec["findings"]:
        if (f["kind"].endswith("MISSED") and f["arm"] in arms
                and (kb_level or motif_only(f["witness"]))):
            f["known"] = issue


def label_conflict(motif, answer):
    """Do two agreeing peers contradict a data_count label? (HermiT follows the spec on
    counting, so a conflict means a wrong label; it must be empty on the control.)"""
    _shape, var, spec = zero_motif(motif)
    if not answer.get("consistent"):
        # An inconsistent KB entails everything, but the random part may be the cause, so
        # the label cannot be judged from the peers here (the probes judge it alone).
        return False
    if spec == "inconsistent":
        holds = False
    else:
        holds = NS_GEN + "P" in (answer.get("unsat") or [])
    return holds != (var == "ent")


def _classify_items(j, classes):
    """One classify answer as a set of items: the KB's inconsistency alone, or every
    unsat class, ⊤-equivalence and closure pair among `classes`."""
    if j.get("consistent") is False:
        return {("KB",)}
    r_unsat, r_te, r_clo = hierarchy_of(j, classes)
    return ({("unsat", c) for c in r_unsat} | {("te", c) for c in r_te}
            | {("pair", s, t2) for s, t2 in r_clo if s not in r_unsat and t2 not in r_te})


def _oracle_holds(ans, item):
    """Does the agreed oracle entail `item`? None without one."""
    if ans is None:
        return None
    if not ans["consistent"]:
        return True
    kind = item[0]
    if kind == "KB":
        return False
    if kind == "unsat":
        return item[1] in ans["unsat"]
    if kind == "te":
        return item[1] in ans["thing_equiv"]
    if kind == "pair":
        s, t2 = item[1], item[2]
        return (s in ans["unsat"] or t2 in ans["thing_equiv"]
                or [s, t2] in [list(x) for x in ans["pairs"]])
    if kind == "type":
        return None  # realize types are judged by the types oracle below
    return None


def order_law(ora, classes, arms):
    """#363 after #630: answers under RUSTDL_WEDGE_NOMINAL_GEN_FIRST=1 and =0 must agree
    where both are definite (status ok, not `incomplete`, not `consistency_undetermined`).
    A one-sided item the oracle refutes is an `order-FP` (a finding); one it confirms is an
    `order-MISSED`, a finding only if the missing side was certified with no trusted Sat,
    else exposed; with no agreed oracle it is a lead. `classify` against `classify_aa` (=1
    twice) is the noise floor, counted apart. Returns (findings, leads, aa_items)."""
    ans = ora.get("answer") if ora.get("verdict") == "agree" else None
    types = ora.get("types") or {}
    types_ok = types.get("verdict") == "agree"
    out, leads = [], []

    def j_of(name):
        a = arms.get(name) or {}
        j = a.get("json") if a.get("status") == "ok" else None
        if j is None or j.get("incomplete") or j.get("consistency_undetermined"):
            return None
        return j

    def certified(name, j):
        if collapsed(j):
            return False
        if name.startswith("classify"):
            return bool(j.get("completeness_guaranteed")) and not j.get("trusted_sat_refutations")
        if name.startswith("consistent"):
            return not (j.get("relies_on_trusted_consistency") or j.get("dropped")
                        or j.get("wedge_clauses_refused") or j.get("data_case_split_risk")
                        or j.get("universal_role_ordinary"))
        return False

    def judge(base, a_name, b_name, a_items, b_items, holds_fn, ja, jb):
        # An inconsistent answer entails every item, so when either side has `KB` only
        # the KB item is compared; otherwise the consistent side's pairs read as one-sided
        # and the miss is charged to the side that answered correctly (#363 MN0).
        kb = {("KB",)}
        if kb & (a_items | b_items):
            # Items elided this way are still an order-FP of their own side if the
            # oracle refutes them; only the MISSED direction is implied.
            for side, items in ((a_name, a_items), (b_name, b_items)):
                for item in sorted(items - kb):
                    if holds_fn(item) is False:
                        out.append({"kind": "order-FP", "tier": "finding",
                                    "witness": "|".join(str(x) for x in item), "arm": side})
            a_items, b_items = a_items & kb, b_items & kb
        for side, mine, other, jm_name, jm in ((a_name, a_items, b_items, b_name, jb),
                                               (b_name, b_items, a_items, a_name, ja)):
            for item in sorted(mine - other):
                # `_classify_items` elides the pairs an unsat subject or a ⊤-equivalent
                # target entails; such a pair is implied by `other`, not missing from it.
                if item[0] == "pair" and (("unsat", item[1]) in other or ("te", item[2]) in other):
                    if holds_fn(item) is False:
                        out.append({"kind": "order-FP", "tier": "finding",
                                    "witness": "|".join(str(x) for x in item), "arm": side})
                    continue
                h = holds_fn(item)
                w = "|".join(str(x) for x in item)
                if h is None:
                    leads.append({"arm": base, "side": side, "witness": w})
                elif h is False:
                    out.append({"kind": "order-FP", "tier": "finding", "witness": w,
                                "arm": side})
                else:
                    tier = "finding" if certified(jm_name, jm) else "exposed"
                    out.append({"kind": "order-MISSED", "tier": tier, "witness": w,
                                "arm": jm_name})

    hold = lambda item: _oracle_holds(ans, item)
    ja, jb = j_of("classify"), j_of("classify_gf0")
    if ja is not None and jb is not None:
        judge("classify", "classify", "classify_gf0", _classify_items(ja, classes),
              _classify_items(jb, classes), hold, ja, jb)
    ka, kb = j_of("consistent"), j_of("consistent_gf0")
    if ka is not None and kb is not None:
        ia = {("KB",)} if ka.get("consistent") is False else set()
        ib = {("KB",)} if kb.get("consistent") is False else set()
        judge("consistent", "consistent", "consistent_gf0", ia, ib, hold, ka, kb)
    ra, rb = j_of("realize"), j_of("realize_gf0")
    if ra is not None and rb is not None:
        def r_items(j):
            if j.get("consistent") is False:
                return {("KB",)}
            return {("type", i["iri"], c) for i in j.get("individuals", [])
                    for c in i.get("types", []) if c in classes}

        def type_hold(item):
            if item[0] == "KB":
                return hold(item)
            if ans is not None and not ans["consistent"]:
                return True  # an inconsistent KB entails every type, as `_oracle_holds` says
            if not types_ok or item[1] not in types["types"]:
                return None  # `score_types` skips an individual the oracle does not type
            return item[2] in types["types"][item[1]]
        judge("realize", "realize", "realize_gf0", r_items(ra), r_items(rb), type_hold, ra, rb)
    sa = (arms.get(SAT_ARM) or {}).get("json") if (arms.get(SAT_ARM) or {}).get("status") == "ok" else None
    sb = (arms.get("sat_gf0") or {}).get("json") if (arms.get("sat_gf0") or {}).get("status") == "ok" else None
    if sa is not None and sb is not None:
        aa_, bb_ = sa.get("answers") or {}, sb.get("answers") or {}
        definite = ("sat", "unsat", "inconsistent")
        both = [c for c in aa_ if aa_[c] in definite and bb_.get(c) in definite]
        ia = {("unsat", c) for c in both if aa_[c] == "unsat"}
        ib = {("unsat", c) for c in both if bb_[c] == "unsat"}
        # `sat` answers `inconsistent` for a KB it finds inconsistent: the KB item.
        if any(aa_[c] == "inconsistent" for c in both):
            ia.add(("KB",))
        if any(bb_[c] == "inconsistent" for c in both):
            ib.add(("KB",))
        judge("sat", SAT_ARM, "sat_gf0", ia, ib, hold, {}, {})
    aa_items = []
    jc = j_of("classify_aa")
    if ja is not None and jc is not None:
        a1, a2 = _classify_items(ja, classes), _classify_items(jc, classes)
        aa_items = ["|".join(str(x) for x in i) for i in sorted(a1 ^ a2)]
    return out, leads, aa_items


def bucket(rec):
    v = rec["oracle"]["verdict"]
    if v != "agree":
        # data_zero: the spec stream is scored whatever the peers say (residual: a
        # ctl case's random-part inconsistency is then judged by rustdl's own recheck).
        if any(f["tier"] == "finding" and not f.get("known")
               for f in rec.get("spec_findings", [])):
            return "finding"
        return v
    if any(a.get("status") != "ok" for a in rec["arms"].values()):
        return "rustdl-fail"
    tiers = {f["tier"] for f in rec["findings"] if not f.get("known")}
    if "finding" in tiers:
        return "finding"
    if "exposed" in tiers:
        return "exposed"
    # data_count: only known residuals (counted apart, never filed).
    return "known" if any(f.get("known") for f in rec["findings"]) else "clean"


# ------------------------------------------------------------------ one case
_CORE = None


def _pin(q):
    global _CORE
    _CORE = q.get()
    os.sched_setaffinity(0, {_CORE})


def _cpu():
    """CPU seconds of this worker and its reaped children (the peers and rustdl). Read
    per case because the pool's forkserver workers are never reaped into the parent's
    rusage, so a `time` around run.py misses nearly all of it."""
    s, c = resource.getrusage(resource.RUSAGE_SELF), resource.getrusage(resource.RUSAGE_CHILDREN)
    return s.ru_utime + s.ru_stime + c.ru_utime + c.ru_stime


def one_case(path, binary, env, cache, out_dir, realize=False, sat=False, order=False):
    dest = Path(out_dir) / "cases" / (Path(path).stem + ".json")
    if dest.exists():
        return json.loads(dest.read_text())
    cpu0 = _cpu()
    text = Path(path).read_text()
    classes = orc.declared_classes(text)
    ora = oracle_for(path, text, cache, realize, Path(out_dir).parent / "augmented")
    head = text.splitlines()[:3]
    motif = next((l.split(":", 1)[1].strip() for l in head if l.startswith("# motif:")), None)
    stratum = next((l.split(":", 1)[1].strip() for l in head
                    if l.startswith("# data-stratum:")), None)
    polarity = next((l.split(":", 1)[1].strip() for l in head if l.startswith("# polarity:")),
                    None)
    rec = {"case": Path(path).stem, "header": text.splitlines()[0], "motif": motif,
           "stratum": stratum,
           "polarity": polarity, "sha256": ora["sha256"],
           "oracle": {"verdict": ora["verdict"], "kinds": ora["kinds"]}, "arms": {},
           "findings": []}
    if realize:
        rec["oracle_types"] = ora["types"]
    zm = zero_motif(motif)
    if ora["verdict"] in ("agree", "peer-disagree") or (zm and ora["verdict"] == "peer-fail"):
        for arm in arms_for(realize, sat, order):
            rec["arms"][arm] = run_arm(binary, arm, path, env)
    if ora["verdict"] == "agree":
        rec["oracle_consistent"] = ora["answer"]["consistent"]
        rec["findings"] = score(ora["answer"], classes, rec["arms"])
        if realize:
            rec["findings"] += score_types(ora["types"], ora["answer"]["consistent"], classes,
                                           rec["arms"])
            rec["types_scored"] = (len(ora["types"]["types"])
                                   if ora["types"].get("verdict") == "agree" else 0)
            rz = rec["arms"].get("realize", {}).get("json") or {}
            rec["types_compared"] = (sum(1 for i in rz.get("individuals", [])
                                         if i["iri"] in ora["types"]["types"])
                                     if ora["types"].get("verdict") == "agree" else 0)
        if sat:
            rec["findings"] += score_sat(ora["answer"], rec["arms"][SAT_ARM])
            for name in (SAT_ARM, "sat_gf0"):
                sa = rec["arms"].get(name)
                if not sa or sa.get("status") != "ok":
                    continue
                bad = sorted(c for c, x in sa["json"]["answers"].items()
                             if x in ("fail", "timeout"))
                if bad and ora["answer"]["consistent"]:
                    # A crash or a cap on a KB the peers call consistent is a failure, not
                    # clean, on either order (both are promoted before the order law runs).
                    sa["status"] = "fail"
                    sa["failed_classes"] = bad[:5]
    if zm and rec["arms"]:
        recheck_log = {}

        @functools.lru_cache(maxsize=1)
        def recheck():
            """rustdl `consistent` on the case without its motif axioms: True if
            consistent (so an inconsistency rustdl reports comes from the motif)."""
            stripped = "\n".join(line for line in text.splitlines()
                                  if line.startswith(("Declaration", "Prefix", "#", "Ontology",
                                                      ")")) or not MOTIF_TOKEN.search(line))
            tmp = Path(out_dir) / "recheck" / (Path(path).stem + ".ofn")
            tmp.parent.mkdir(parents=True, exist_ok=True)
            tmp.write_text(stripped + "\n")
            a2 = run_arm(binary, "consistent", tmp, env)
            recheck_log.update({"status": a2.get("status"),
                                "consistent": (a2.get("json") or {}).get("consistent")})
            return recheck_counts(a2)
        rec["spec_findings"], judged = score_spec(motif, rec["arms"], classes, recheck)
        rec["recheck"] = recheck_log
        k_, h_ = ora.get("konclude") or {}, ora.get("hermit") or {}
        peers_consistent = (k_.get("status") == "ok" and h_.get("status") == "ok"
                            and k_.get("consistent") is True and h_.get("consistent") is True)
        rec["spec_overridden"] = [f for f in rec["findings"]
                                  if spec_owned(f, judged, motif, peers_consistent)]
        rec["findings"] = [f for f in rec["findings"]
                           if not spec_owned(f, judged, motif, peers_consistent)]
        rec["findings"] += rec["spec_findings"]
        if motif.startswith("c_"):
            tag_known(rec, motif)
            if ora["verdict"] == "agree" and ora.get("answer") is not None:
                rec["label_conflict"] = label_conflict(motif, ora["answer"])
    if zm and motif.startswith("z_"):
        # #640 withholds the guarantee whenever a -0 or a [0, 0] facet occurs.
        rec["zero_split"] = bool(ZERO_SPLIT.search(text))
    if ora["verdict"] == "peer-disagree":
        rec["sides"] = sides(ora, classes, rec["arms"])
        hans = hermit_superset(ora)
        if hans is not None:
            # Declared before the data_range control (#363): Konclude under-reports data
            # entailments (case splits, counting), so where HermiT's answer strictly
            # contains Konclude's, rustdl is also scored against HermiT, in a separate tier.
            # The case stays peer-disagree; every finding here is adjudicated by hand.
            rec["hermit_superset"] = True
            rec["hermit_findings"] = score(hans, classes, rec["arms"])
            if sat and SAT_ARM in rec["arms"] and rec["arms"][SAT_ARM].get("json"):
                rec["hermit_findings"] += score_sat(hans, rec["arms"][SAT_ARM])
    rec["bucket"] = bucket(rec)
    if order and rec["arms"]:
        found, leads, aa_items = order_law(ora, classes, rec["arms"])
        rec["order_findings"], rec["order_leads"], rec["order_aa"] = found, leads, aa_items
        rec["findings"] += found
        rec["bucket"] = bucket(rec)
    # keep the per-case record small: drop the raw JSON of clean arms
    for name, a in rec["arms"].items():
        j = a.pop("json", None)
        if name in (SAT_ARM, "sat_gf0") and j is not None:
            vals = list(j["answers"].values())
            a["summary"] = {k: vals.count(k) for k in ("sat", "unsat", "unknown", "inconsistent",
                                                         "timeout", "fail", "skipped-after-hang")}
            continue
        if j is not None:
            a["summary"] = {k: j.get(k) for k in (
                "consistent", "incomplete", "completeness_guaranteed",
                "relies_on_trusted_consistency", "wedge_clauses_refused",
                "trusted_sat_refutations", "wedge_hierarchy_blind", "dropped",
                "consistency_undetermined", "universal_role_ordinary",
                "data_case_split_risk", "collapsed_operands",
                # wedge telemetry (#630 / MN1): a stall or merge-churn stop
                "consistency_wedge_stalled", "wedge_merge_churn_stops",
                "consistency_wedge_merge_churn_stops", "stalled_wedge_fallback")}
    rec["cpu_s"] = round(_cpu() - cpu0, 3)
    dest.parent.mkdir(parents=True, exist_ok=True)
    tmp = dest.with_suffix(".part")
    tmp.write_text(json.dumps(rec))
    tmp.replace(dest)
    return rec


def collapsed(j):
    """#538: an n-ary axiom repeated an operand, read as a set by rustdl, as a list by the
    peers (`docs/json-schema.md`, `collapsed_operands`)."""
    return bool((j.get("collapsed_operands") or {}).get("axioms"))


def hermit_superset(ora):
    """HermiT's answer when it strictly contains Konclude's (every Konclude entailment is
    HermiT's, and HermiT has more); else None. Inconsistency contains everything."""
    k, h = ora.get("konclude") or {}, ora.get("hermit") or {}
    if k.get("status") != "ok" or h.get("status") != "ok":
        return None
    if not h["consistent"]:
        return {"consistent": False} if k["consistent"] else None
    if not k["consistent"]:
        return None
    hu, hte = set(h["unsat"]), set(h["thing_equiv"])
    ku, kte = set(k["unsat"]), set(k["thing_equiv"])
    if not ku <= hu or not kte <= hte:
        return None

    def h_entails(s, t2):
        """HermiT entails s ⊑ t2: listed, s unsat, or t2 ≡ ⊤."""
        return (s, t2) in hpairs or s in hu or t2 in hte

    hpairs = {tuple(x) for x in h["pairs"]}
    # Every Konclude pair, none excluded: a Konclude-only X ⊑ D with D HermiT-unsat (and X
    # not) is an entailment HermiT lacks, so the case is not a superset (#643 review).
    if not all(h_entails(s, t2) for s, t2 in (tuple(x) for x in k["pairs"])):
        return None
    excl = hu | hte
    kp, hp = orc.pairs_excluding(k, excl), orc.pairs_excluding(h, excl)
    if ku == hu and kte == hte and kp == hp:
        return None   # not strict: the peers agree on everything this compares
    return {"consistent": True, "unsat": h["unsat"], "thing_equiv": h["thing_equiv"],
            "pairs": sorted([s, t2] for s, t2 in hp)}


def sides(ora, classes, arms):
    """On a peer disagreement, which peer rustdl's classify agrees with, per kind."""
    j = arms.get("classify", {}).get("json")
    k, h = ora["konclude"], ora["hermit"]
    if j is None or k.get("status") != "ok" or h.get("status") != "ok":
        return "n/a"
    rc = bool(j.get("consistent"))
    if k["consistent"] != h["consistent"]:
        return "konclude" if rc == k["consistent"] else "hermit"
    if not rc or not k["consistent"]:
        return "n/a"
    r_unsat, r_te, r_clo = hierarchy_of(j, classes)
    kk = {tuple(p) for p in k["pairs"]}
    hh = {tuple(p) for p in h["pairs"]}
    votes = []
    if set(k["unsat"]) != set(h["unsat"]):
        votes.append("konclude" if r_unsat == set(k["unsat"]) else
                     "hermit" if r_unsat == set(h["unsat"]) else "neither")
    k_te, h_te = set(k["thing_equiv"]), set(h["thing_equiv"])
    if k_te != h_te:
        # rustdl does not mark `C ≡ owl:Thing`: it puts every class under C. So on the
        # disputed classes only, read "everything satisfiable is below C" as C ≡ Thing.
        sat = classes - r_unsat
        disputed = k_te ^ h_te
        r_has = {c for c in disputed
                 if c in r_te or all((x, c) in r_clo for x in sat if x != c)}
        votes.append("konclude" if r_has == disputed & k_te else
                     "hermit" if r_has == disputed & h_te else "neither")
    excl = set(k["unsat"]) | set(h["unsat"]) | k_te | h_te
    diff = {p for p in kk ^ hh if not set(p) & excl}
    if diff:
        votes.append("konclude" if all((p in r_clo) == (p in kk) for p in diff) else
                     "hermit" if all((p in r_clo) == (p in hh) for p in diff) else "neither")
    return ",".join(votes) or "n/a"


# ------------------------------------------------------------------ commands
def parse_env(items):
    env = {}
    for it in items or ():
        k, _, v = it.partition("=")
        env[k] = v
    return env


def cmd_gen(a):
    return 1 if gen.generate(a.seed, a.n, a.cases, a.profile, a.start) else 0


def cmd_run(a):
    out = Path(a.out) / a.tag
    out.mkdir(parents=True, exist_ok=True)
    env = parse_env(a.env)
    files = sorted(Path(a.cases).glob("case-*.ofn"))
    if a.first:
        files = files[: a.first]
    (out / "manifest.json").write_text(json.dumps({
        "tag": a.tag, "binary": a.bin, "env": env, "cases": str(a.cases), "n": len(files),
        "rustdl_cap_s": RUSTDL_CAP, "peer_cap_s": orc.PEER_CAP, "cores": a.cores,
        "realize": a.realize, "sat": a.sat, "order": a.order, "gen_hash": gen.gen_hash(),
        "oracle_version": orc.ORACLE_VERSION},
        indent=1))
    cores = [int(c) for c in a.cores.split(",")]
    import multiprocessing as mp
    q = mp.Manager().Queue()
    for c in cores:
        q.put(c)
    done = 0
    with futures.ProcessPoolExecutor(max_workers=len(cores), initializer=_pin,
                                     initargs=(q,)) as ex:
        futs = {ex.submit(one_case, str(f), a.bin, env, a.oracle_cache, str(out), a.realize,
                          a.sat, a.order): f
                for f in files}
        for f in futures.as_completed(futs):
            done += 1
            try:
                r = f.result()
                print(f"[{done}/{len(files)}] {r['case']} {r['bucket']}", flush=True)
            except Exception as exc:  # noqa: BLE001
                print(f"[{done}/{len(files)}] {futs[f].stem} ERROR {exc!r}", flush=True)
    return cmd_report(argparse.Namespace(out=a.out, tag=a.tag, first=a.first))


def load(out, tag, first=None):
    recs = {}
    for p in sorted((Path(out) / tag / "cases").glob("case-*.json")):
        recs[p.stem] = json.loads(p.read_text())
    if first:
        keep = sorted(recs)[:first]
        recs = {k: recs[k] for k in keep}
    return recs


def cmd_report(a):
    recs = load(a.out, a.tag, getattr(a, "first", None))
    buckets = Counter(r["bucket"] for r in recs.values())
    kinds = Counter((f["kind"], f["tier"]) for r in recs.values() for f in r["findings"])
    case_kinds = Counter((f["kind"], f["tier"]) for r in recs.values()
                         for f in {(x["kind"], x["tier"]): x for x in r["findings"]}.values())
    disagree = Counter((tuple(r["oracle"]["kinds"]), r.get("sides", "n/a"))
                       for r in recs.values() if r["bucket"] == "peer-disagree")
    fails = Counter(f"{arm}:{a2.get('status')}" for r in recs.values()
                    for arm, a2 in r["arms"].items() if a2.get("status") != "ok")
    peer_fail = Counter(tuple(r["oracle"]["kinds"]) for r in recs.values()
                        if r["bucket"] in ("peer-fail", "invalid"))
    def guaranteed(rs):
        """Share of agreed, consistent, classify-ok cases reporting completeness_guaranteed:
        the cases on which a classify miss is a finding."""
        n = g = 0
        for r in rs:
            s = (r["arms"].get("classify") or {}).get("summary") or {}
            if r["oracle"]["verdict"] == "agree" and s.get("consistent"):
                n += 1
                g += bool(s.get("completeness_guaranteed"))
        return {"scored": n, "guaranteed": g, "rate": round(g / n, 4) if n else None}

    by_motif = {}
    for r in recs.values():
        if r.get("motif"):
            by_motif.setdefault(r["motif"], []).append(r)

    def denominators(rs):
        """What a motif's cases actually scored: agreed cases, consistent or not, and
        individuals whose types both peers agree on. A zero here is not a clean result."""
        rs = list(rs)
        agreed = [r for r in rs if r["oracle"]["verdict"] == "agree"]
        return {"cases": len(rs), "agreed": len(agreed),
                "agreed_consistent": sum(r.get("oracle_consistent") is True for r in agreed),
                "peer_disagree": sum(r["bucket"] == "peer-disagree" for r in rs),
                "types_peer_disagree": sum((r.get("oracle_types") or {}).get("verdict")
                                           == "peer-disagree" for r in rs),
                "individuals_scored": sum(r.get("types_scored", 0) for r in rs),
                # individuals the realize arm actually reported and that were compared
                "individuals_compared": sum(r.get("types_compared", 0) for r in rs),
                "finding_cases": sum(r["bucket"] == "finding" for r in rs)}
    def summ(r, arm="classify"):
        return (r["arms"].get(arm) or {}).get("summary") or {}

    def tiers(rs):
        """The data_range tiers: agreed consistent classify cases, those certified
        (`completeness_guaranteed`), and those certified with no #589 split risk."""
        rs = [r for r in rs if r["oracle"]["verdict"] == "agree" and summ(r).get("consistent")]
        g = [r for r in rs if summ(r).get("completeness_guaranteed")]
        return {"scored": len(rs), "guaranteed": len(g),
                "guaranteed_no_split_risk": sum(not summ(r).get("data_case_split_risk")
                                                for r in g),
                "split_risk": sum(bool(summ(r).get("data_case_split_risk")) for r in rs)}

    by_stratum = {}
    for r in recs.values():
        if r.get("stratum"):
            by_stratum.setdefault(r["stratum"], []).append(r)

    def miss_reason(r):
        """Why an exposed classify miss is not a finding: the first declared reason."""
        s = summ(r)
        if collapsed(s):
            return "collapsed_operands"
        for k in ("incomplete", "dropped", "data_case_split_risk", "universal_role_ordinary",
                  "relies_on_trusted_consistency", "wedge_hierarchy_blind"):
            if s.get(k):
                return k
        if (s.get("trusted_sat_refutations") or 0) > 0:
            return "trusted_sat_refutations"
        return "not_guaranteed_other"

    miss_reasons = Counter(miss_reason(r) for r in recs.values()
                           if any(f["tier"] == "exposed" and f["kind"].endswith("MISSED")
                                  and f["arm"] == "classify" for f in r["findings"]))
    # #589 / D10: a certificate must never coexist with a declared reason to doubt it.
    cert_conflicts = sorted(
        c for c, r in recs.items() if summ(r).get("completeness_guaranteed")
        and (summ(r).get("data_case_split_risk") or summ(r).get("dropped")
             or summ(r).get("incomplete")))
    rep = {
        "tag": a.tag, "n": len(recs), "buckets": dict(buckets),
        "tiers_by_stratum": {s: tiers(rs) for s, rs in sorted(by_stratum.items())},
        "classify_exposed_miss_reasons": dict(miss_reasons),
        "hermit_superset": {
            "cases": sum(bool(r.get("hermit_superset")) for r in recs.values()),
            "finding_cases": sorted(c for c, r in recs.items() if any(
                f["tier"] == "finding" for f in r.get("hermit_findings", []))),
            "findings_by_kind_tier": dict(Counter(
                f"{f['kind']}/{f['tier']}" for r in recs.values()
                for f in r.get("hermit_findings", [])))},
        "certificate_conflicts": cert_conflicts,
        # data_zero (#363 after #590): the spec stream, and the inverse of #640's gate.
        "spec": {
            "cases": sum("spec_findings" in r for r in recs.values()),
            "findings_by_kind_tier": dict(Counter(
                f"{f['kind']}/{f['tier']}" for r in recs.values()
                for f in r.get("spec_findings", []))),
            "finding_cases": sorted(c for c, r in recs.items() if any(
                f["tier"] == "finding" for f in r.get("spec_findings", []))),
            "overrode_peer_findings": sorted(c for c, r in recs.items()
                                             if r.get("spec_overridden")),
            "certified_by_shape": {
                s: {"cases": sum(1 for r in recs.values() if (r.get("motif") or "")
                                 .startswith(s + "/")),
                    "certified": sum(1 for r in recs.values() if (r.get("motif") or "")
                                     .startswith(s + "/")
                                     and summ(r).get("completeness_guaranteed"))}
                for s in gen.ZERO_SPEC}},
        # data_count (#363 after #647): known residuals per tag, certified (finding
        # tier: completeness_guaranteed or the consistent gate) vs signalled (exposed),
        # and per arm; the certifiable denominator (cases of a tagged shape whose
        # classify was certified at all); and label-vs-agreed-peer conflicts (must be
        # empty: HermiT follows the spec on counting).
        "known": {
            tag: {
                "cases": sum(1 for r in recs.values() if any(
                    f.get("known") == tag for f in r["findings"])),
                "certified_cases": sum(1 for r in recs.values() if any(
                    f.get("known") == tag and f["tier"] == "finding" for f in r["findings"])),
                "by_arm_tier": dict(Counter(
                    f"{f['arm']}/{f['tier']}" for r in recs.values() for f in r["findings"]
                    if f.get("known") == tag)),
                "certifiable_cases": sum(
                    1 for r in recs.values()
                    if (r.get("motif") or "").startswith("c_")
                    and r["motif"].split("/")[2] == "ent"
                    and (gen.count_known(r["motif"].split("/")[0], count_form(r["motif"]))
                         or ("",))[0] == tag
                    and summ(r).get("completeness_guaranteed")),
            } for tag in ("#645", "#650", "#651")},
        "label_conflicts": sorted(c for c, r in recs.items() if r.get("label_conflict")),
        # wedge_nominal (#363 after #630): the order law, and the wedge telemetry MN1 is
        # judged on: a stall or a merge-churn stop on the default `classify` arm, the arm
        # the MN1 criterion was declared on (only classify JSON carries these fields).
        "order": {
            "cases": sum("order_findings" in r for r in recs.values()),
            "findings_by_kind_tier": dict(Counter(
                f"{f['kind']}/{f['tier']}/{f['arm']}" for r in recs.values()
                for f in r.get("order_findings", []))),
            "finding_cases": sorted(c for c, r in recs.items() if any(
                f["tier"] == "finding" for f in r.get("order_findings", []))),
            "lead_cases": sorted(c for c, r in recs.items() if r.get("order_leads")),
            "aa_noise_cases": sorted(c for c, r in recs.items() if r.get("order_aa")),
        },
        "wedge_telemetry_cases": sorted(
            c for c, r in recs.items() if any(
                (a.get("summary") or {}).get("consistency_wedge_stalled")
                or (a.get("summary") or {}).get("wedge_merge_churn_stops")
                or (a.get("summary") or {}).get("consistency_wedge_merge_churn_stops")
                for name, a in r["arms"].items() if name == "classify")),
        "zero_certificate_conflicts": sorted(
            c for c, r in recs.items() if r.get("zero_split")
            and any(summ(r, arm).get("completeness_guaranteed")
                    for arm in ("classify", "satonly"))),
        "guaranteed": guaranteed(recs.values()),
        "guaranteed_by_motif": {m: guaranteed(rs) for m, rs in sorted(by_motif.items())},
        "denominators_by_motif": {m: denominators(rs) for m, rs in sorted(by_motif.items())},
        "findings_by_kind_tier": {f"{k}/{t}": n for (k, t), n in sorted(kinds.items())},
        "cases_by_kind_tier": {f"{k}/{t}": n for (k, t), n in sorted(case_kinds.items())},
        "finding_cases": sorted(c for c, r in recs.items() if r["bucket"] == "finding"),
        "peer_disagree": {f"{'+'.join(k)} rustdl-sides:{s}": n for (k, s), n in disagree.items()},
        "peer_fail_or_invalid": {"+".join(k): n for k, n in peer_fail.items()},
        "rustdl_arm_failures": dict(fails),
        "sat_answers": dict(sum((Counter((r["arms"].get(SAT_ARM) or {}).get("summary") or {})
                                 for r in recs.values()), Counter())),
        "sat_fail_on_agreed_consistent": sorted(
            c for c, r in recs.items() if (r["arms"].get(SAT_ARM) or {}).get("status") == "fail"),
        "cpu_s_measured": round(sum(r.get("cpu_s", 0) for r in recs.values()), 1),
        "cases_without_cpu": sum("cpu_s" not in r for r in recs.values()),
    }
    Path(a.out, a.tag, "report.json").write_text(json.dumps(rep, indent=1))
    print(json.dumps(rep, indent=1))
    return 0


def differential(control, mutant):
    """Per case, the (kind, tier, witness) findings in the mutant and not the control."""
    out = {}
    for case, m in mutant.items():
        c = control.get(case)
        if c is None:
            continue
        if m["oracle"]["verdict"] != "agree":
            # data_zero: the spec stream is scored whatever the peers say (residual: a
        # ctl case's random-part inconsistency is then judged by rustdl's own recheck).
            if "spec_findings" not in m:
                continue
            m = {"findings": m["spec_findings"]}
            c = {"findings": c.get("spec_findings", [])}
        base = {(f["kind"], f["witness"]) for f in c["findings"]}
        base_finding = {(f["kind"], f["witness"]) for f in c["findings"]
                        if f["tier"] == "finding"}
        # New, or promoted to the finding tier: a miss the control declares (exposed) that
        # the mutant certifies is a detection (MD1, #589's signal removed). A demotion is not.
        new = [f for f in m["findings"] if (f["kind"], f["witness"]) not in base
               or (f["tier"] == "finding" and (f["kind"], f["witness"]) not in base_finding)]
        if new:
            out[case] = new
    return out


def hermit_differential(control, mutant):
    """`differential` for the `hermit_superset` tier: findings new at the finding tier or
    promoted to it (#643 review: it compared (kind, witness) only, so MD1's promotions
    in 16 such cases read as none)."""
    out = {}
    for case, m in mutant.items():
        c = control.get(case)
        if c is None or not m.get("hermit_superset"):
            continue
        base_finding = {(f["kind"], f["witness"]) for f in c.get("hermit_findings", [])
                        if f["tier"] == "finding"}
        new = [f for f in m.get("hermit_findings", [])
               if f["tier"] == "finding" and (f["kind"], f["witness"]) not in base_finding]
        if new:
            out[case] = new
    return out


def cmd_retag(a):
    """Recompute data_count known tags and buckets from stored records (the tags depend
    only on a record's findings and motif), with no rustdl or peer run."""
    d = Path(a.out, a.tag, "cases")
    n = 0
    for f in sorted(d.glob("*.json")):
        rec = json.loads(f.read_text())
        motif = rec.get("motif") or ""
        if not motif.startswith("c_"):
            continue
        for x in rec["findings"]:
            x.pop("known", None)
        tag_known(rec, motif)
        rec["bucket"] = bucket(rec)
        f.write_text(json.dumps(rec))
        n += 1
    print(f"retagged {n} records")
    return 0


def cmd_resides(a):
    """Recompute `sides` for the peer-disagree cases of a run (reruns classify only)."""
    out = Path(a.out) / a.tag
    man = json.loads((out / "manifest.json").read_text())
    for p in sorted((out / "cases").glob("case-*.json")):
        rec = json.loads(p.read_text())
        if rec["bucket"] != "peer-disagree":
            continue
        case = Path(man["cases"]) / f"{rec['case']}.ofn"
        ora = orc.oracle(case, a.oracle_cache)
        arms = {"classify": run_arm(man["binary"], "classify", case, man["env"])}
        rec["sides"] = sides(ora, orc.declared_classes(case.read_text()), arms)
        p.write_text(json.dumps(rec))
    return cmd_report(argparse.Namespace(out=a.out, tag=a.tag, first=None))


def split_detections(mutant, diff):
    """Split a differential by how much it can be trusted.

    `finding`: a new finding-tier result (FPs are never budget-exempt).
    `exposed`: a new exposed-tier miss, with no deadline in the mutant's arm.
    `budget_cut`: a new exposed-tier miss where the mutant's arm reported
      `incomplete: true`; under load these appear with no fault at all, so they are
      reported but never counted as a detection.
    `pre_check`: classify's consistency pre-check tier, informational only."""
    out = {"finding": {}, "exposed": {}, "budget_cut": {}, "pre_check": {}}
    for case, fs in diff.items():
        arms = mutant[case]["arms"]
        for f in fs:
            if f["tier"] == "finding":
                key = "finding"
            elif f["tier"] == "pre-check":
                key = "pre_check"
            elif (arms.get(f["arm"], {}).get("summary") or {}).get("incomplete"):
                key = "budget_cut"
            else:
                key = "exposed"
            out[key].setdefault(case, []).append(f)
    return out


def cmd_detect(a):
    control = load(a.out, a.control, a.first)
    mutant = load(a.out, a.mutant, a.first)
    diff = differential(control, mutant)
    hdiff = hermit_differential(control, mutant)
    split = split_detections(mutant, diff)
    counted = sorted(set(split["finding"]) | set(split["exposed"]))
    first = {}
    for case in sorted(diff):
        for f in diff[case]:
            first.setdefault(f["kind"], case)
    rep = {
        "control": a.control, "mutant": a.mutant, "n_compared": len(mutant),
        "detecting_cases": len(counted),
        "detecting_cases_by_split": {k: len(v) for k, v in split.items()},
        "first_detecting_case": counted[0] if counted else None,
        "differing_cases": len(diff),
        "hermit_superset_detecting_cases": sorted(hdiff),
        "by_kind": dict(Counter(f["kind"] for fs in diff.values() for f in fs)),
        "by_kind_tier": dict(Counter(f"{f['kind']}/{f['tier']}" for fs in diff.values()
                                     for f in fs)),
        "first_case_by_kind": first,
        "cases": {c: fs[:5] for c, fs in sorted(diff.items())[:20]},
        # every detecting case (the 20-case `cases` sample above truncates: #638 review)
        "all_detecting_cases": counted,
    }
    Path(a.out, a.mutant, f"detect-vs-{a.control}.json").write_text(json.dumps(rep, indent=1))
    print(json.dumps(rep, indent=1))
    return 0


# ------------------------------------------------------------------ self-test
def self_test():
    """Fabricated (oracle, rustdl) triples: one per kind and gate tier."""
    A, B, C = "http://g#A", "http://g#B", "http://g#C"
    classes = {A, B, C}
    cons = {"consistent": True, "unsat": [], "thing_equiv": [], "pairs": [[A, B]]}
    inc = {"consistent": False}

    def cj(**kw):
        j = {"consistent": True, "incomplete": False, "completeness_guaranteed": True,
             "unsatisfiable": [], "equivalent_groups": [], "direct_subsumptions": [[A, B]]}
        j.update(kw)
        return {"status": "ok", "json": j}

    def kj(**kw):
        j = {"consistent": True, "incomplete": False, "relies_on_trusted_consistency": False,
             "wedge_clauses_refused": 0, "dropped": {}}
        j.update(kw)
        return {"status": "ok", "json": j}

    def kinds(o, **arms):
        base = {"classify": cj(), "satonly": cj(), "consistent": kj()}
        base.update(arms)
        return sorted((f["kind"], f["tier"], f["witness"]) for f in score(o, classes, base))

    fails = 0

    def ok(name, got, want):
        nonlocal fails
        good = got == want
        fails += not good
        print(f"{'ok  ' if good else 'FAIL'} {name}: got {got}, want {want}")

    ok("all agree is clean", kinds(cons), [])
    ok("pair-FP", kinds(cons, classify=cj(direct_subsumptions=[[A, B], [B, C]])),
       [("pair-FP", "finding", f"{A}|{C}"), ("pair-FP", "finding", f"{B}|{C}")])
    ok("pair-FP is not budget-exempt",
       kinds(cons, classify=cj(direct_subsumptions=[[A, B], [B, C]], incomplete=True,
                               completeness_guaranteed=False))[:1],
       [("pair-FP", "finding", f"{A}|{C}")])
    ok("unsat-FP", kinds(cons, classify=cj(unsatisfiable=[C])), [("unsat-FP", "finding", C)])
    ok("Thing-equivalence FP",
       kinds(cons, classify=cj(equivalent_groups=[[THING, C]])),
       [("pair-FP", "finding", f"{THING}|{C}")])
    ok("consistency-FP on classify", kinds(cons, classify=cj(consistent=False)),
       [("consistency-FP", "finding", "KB")])
    ok("consistency-FP on consistent", kinds(cons, consistent=kj(consistent=False)),
       [("consistency-FP", "finding", "KB")])
    ok("satonly-FP", kinds(cons, satonly=cj(direct_subsumptions=[[A, B], [C, A]])),
       [("satonly-FP", "finding", f"{C}|{A}"), ("satonly-FP", "finding", f"{C}|{B}")])
    ok("satonly misses are not scored", kinds(cons, satonly=cj(direct_subsumptions=[])), [])
    ok("MISSED-guaranteed", kinds(cons, classify=cj(direct_subsumptions=[])),
       [("pair-MISSED", "finding", f"{A}|{B}")])
    ok("MISSED-exposed",
       kinds(cons, classify=cj(direct_subsumptions=[], completeness_guaranteed=False)),
       [("pair-MISSED", "exposed", f"{A}|{B}")])
    ok("unsat-MISSED exposed",
       kinds(dict(cons, unsat=[C]), classify=cj(completeness_guaranteed=False)),
       [("unsat-MISSED", "exposed", C)])
    ok("oracle inconsistent: classify consistent is pre-check, consistent is a finding",
       kinds(inc), [("consistency-MISSED", "finding", "KB"),
                    ("consistency-MISSED", "pre-check", "KB")])
    ok("oracle inconsistent: gated consistent miss is exposed",
       kinds(inc, consistent=kj(relies_on_trusted_consistency=True)),
       [("consistency-MISSED", "exposed", "KB"), ("consistency-MISSED", "pre-check", "KB")])
    ok("oracle inconsistent: a declared universal role exposes it",
       kinds(inc, consistent=kj(universal_role_ordinary=True)),
       [("consistency-MISSED", "exposed", "KB"), ("consistency-MISSED", "pre-check", "KB")])
    ok("oracle inconsistent: a declared data case split exposes it",
       kinds(inc, consistent=kj(data_case_split_risk=True)),
       [("consistency-MISSED", "exposed", "KB"), ("consistency-MISSED", "pre-check", "KB")])
    ok("a consistency-FP stays a finding under a declared universal role",
       kinds(cons, consistent=kj(consistent=False, universal_role_ordinary=True)),
       [("consistency-FP", "finding", "KB")])
    ok("oracle inconsistent: refused clauses expose it",
       kinds(inc, consistent=kj(wedge_clauses_refused=2)),
       [("consistency-MISSED", "exposed", "KB"), ("consistency-MISSED", "pre-check", "KB")])
    ok("oracle inconsistent, rustdl agrees: clean",
       kinds(inc, classify=cj(consistent=False), satonly=cj(consistent=False),
             consistent=kj(consistent=False)), [])
    ok("Thing-equivalent class excluded from pairs",
       kinds(dict(cons, thing_equiv=[C], pairs=[[A, B]]),
             classify=cj(direct_subsumptions=[[A, B], [A, C]], equivalent_groups=[[THING, C]])),
       [])
    rec = {"oracle": {"verdict": "agree"}, "arms": {"classify": {"status": "timeout"}},
           "findings": []}
    ok("timeout bucket", bucket(rec), "rustdl-fail")
    m = {"x": {"oracle": {"verdict": "agree"},
               "findings": [{"kind": "pair-FP", "tier": "finding", "witness": "a|b"},
                            {"kind": "pair-MISSED", "tier": "exposed", "witness": "c|d"}]}}
    c = {"x": {"oracle": {"verdict": "agree"},
               "findings": [{"kind": "pair-MISSED", "tier": "exposed", "witness": "c|d"}]}}
    ok("differential keeps only new findings",
       [f["kind"] for f in differential(c, m)["x"]], ["pair-FP"])
    mm = {"x": {"arms": {"classify": {"summary": {"incomplete": True}}},
                "oracle": {"verdict": "agree"}}}
    sp = split_detections(mm, {"x": [{"kind": "pair-MISSED", "tier": "exposed", "arm": "classify",
                                       "witness": "a|b"},
                                      {"kind": "pair-FP", "tier": "finding", "arm": "classify",
                                       "witness": "c|d"}]})
    ok("a deadline-cut exposed miss is not a detection, an FP is",
       ({k: len(v) for k, v in sp.items()}),
       {"finding": 1, "exposed": 0, "budget_cut": 1, "pre_check": 0})
    # #502: oracle.declared_classes reads full IRIs and any prefix, not only `:Name`.
    ok("declared_classes: `:`, `<IRI>` and `ex:` forms",
       sorted(orc.declared_classes(
           "Prefix(:=<http://g#>)\nPrefix(ex:=<http://x#>)\nOntology(\n"
           "Declaration(Class(:A))\nDeclaration(Class(<http://y#B>))\n"
           "Declaration(Class(ex:C))\nDeclaration(Class(owl:Thing))\n"
           "Declaration(ObjectProperty(:r))\n)")),
       ["http://g#A", "http://x#C", "http://y#B"])
    # ---- the realize arm (role-polarity fuzz)
    aug, nmap = augment("# gen x\nPrefix(:=<http://g#>)\nOntology(<http://g/o>\n"
                        "Declaration(Class(:A))\nDeclaration(NamedIndividual(:a))\n"
                        "Declaration(NamedIndividual(:b))\nClassAssertion(:A :a)\n)\n")
    ok("augment adds N_x ≡ {x} per individual",
       ("EquivalentClasses(:N__a ObjectOneOf(:a))" in aug,
        "Declaration(Class(:N__b))" in aug, nmap),
       (True, True, {"http://g#N__a": "http://g#a", "http://g#N__b": "http://g#b"}))
    Na, Nb, xa, xb = "http://g#N__a", "http://g#N__b", "http://g#a", "http://g#b"

    def peer(pairs, te=(), unsat=()):
        return {"status": "ok", "consistent": True, "unsat": sorted(unsat),
                "thing_equiv": sorted(te), "pairs": sorted(list(q) for q in pairs)}
    nm = {Na: xa, Nb: xb}
    ok("types: N_x ⊑ C rows, Thing-equivalent classes added",
       peer_types(peer([(Na, A), (Na, B)], te=[C]), classes, nm),
       {xa: [A, B, C], xb: [C]})
    ok("types: C ≡ {x} (pairs both ways) gives x : C; N_y rows never leak",
       peer_types(peer([(Na, A), (A, Na), (Na, Nb), (Nb, Na)]), classes, nm),
       {xa: [A], xb: []})
    ok("types: N_x Thing-equivalent means exactly the Thing-equivalent classes",
       peer_types(peer([(Na, A)], te=[Na, B]), classes, nm), {xa: [B], xb: [B]})
    ora = {"sha256": "s", "verdict": "peer-disagree", "kinds": ["pairs"],
           "konclude": peer([(A, B), (Na, A)]), "hermit": peer([(A, B), (Na, A), (Na, B)])}
    pr = project(ora, classes, nm)
    ok("a types-only disagreement keeps the classify projection scored",
       (pr["verdict"], pr["answer"]["pairs"], pr["types"]["verdict"], pr["types"]["individuals"]),
       ("agree", [[A, B]], "peer-disagree", [xa]))
    ora["hermit"] = peer([(A, B), (Na, A)])
    pr = project(ora, classes, nm)
    ok("agreeing peers give the types", pr["types"], {"verdict": "agree",
                                                      "types": {xa: [A], xb: []}})
    trec = {"verdict": "agree", "types": {xa: [A], xb: []}}

    def rz(types_a, cons=None):
        j = {"individuals": [{"iri": xa, "types": types_a}, {"iri": xb, "types": []}]}
        if cons is not None:
            j = {"consistent": cons}
        return {"status": "ok", "json": j}

    def tk(cons, **arms):
        return sorted((f["kind"], f["tier"], f["witness"], f["arm"])
                      for f in score_types(trec, cons, classes, arms))
    ok("types agree: clean", tk(True, realize=rz([A]), realize_satonly=rz([A])), [])
    ok("type-FP and satonly-type-FP are findings",
       tk(True, realize=rz([A, B]), realize_satonly=rz([C])),
       [("satonly-type-FP", "finding", f"{xa}|{C}", "realize_satonly"),
        ("type-FP", "finding", f"{xa}|{B}", "realize")])
    ok("a missed type is exposed, and only on the full arm",
       tk(True, realize=rz([]), realize_satonly=rz([])),
       [("type-MISSED", "exposed", f"{xa}|{A}", "realize")])
    ok("realize refusing a consistent KB is a consistency-FP",
       tk(True, realize=rz([], cons=False)), [("consistency-FP", "finding", "KB", "realize")])
    ok("realize refusing an inconsistent KB is clean", tk(False, realize=rz([], cons=False)), [])
    ok("realize answering on an inconsistent KB is an exposed miss",
       tk(False, realize=rz([A])), [("consistency-MISSED", "exposed", "KB", "realize")])
    ok("types not agreed: no type scoring",
       sorted(f["kind"] for f in score_types({"verdict": "peer-disagree"}, True, classes,
                                             {"realize": rz([A, B])})), [])
    def sk(o, answers):
        return sorted((f["kind"], f["tier"], f["witness"])
                      for f in score_sat(o, {"status": "ok", "json": {"answers": answers}}))
    ok("sat agrees: clean", sk(dict(cons, unsat=[C]), {A: "sat", B: "sat", C: "unsat"}), [])
    ok("sat-FP is a finding, sat-MISSED exposed, unknown unscored",
       sk(dict(cons, unsat=[C]), {A: "unsat", B: "unknown", C: "sat"}),
       [("sat-FP", "finding", A), ("sat-MISSED", "exposed", C)])
    ok("an inconsistent KB: every sat answer is an exposed miss",
       sk(inc, {A: "sat", B: "unsat"}), [("sat-MISSED", "exposed", A)])
    ok("sat refusing a consistent KB is a consistency-FP",
       sk(cons, {A: "inconsistent", B: "inconsistent", C: "inconsistent"}),
       [("consistency-FP", "finding", "KB")])
    ok("sat refusing an inconsistent KB is clean", sk(inc, {A: "inconsistent"}), [])
    _ctl = {"x": {"oracle": {"verdict": "agree"}, "findings": [
        {"kind": "unsat-MISSED", "tier": "exposed", "witness": C, "arm": "classify"}]}}
    _mut = {"x": {"oracle": {"verdict": "agree"}, "findings": [
        {"kind": "unsat-MISSED", "tier": "finding", "witness": C, "arm": "classify"}]}}
    ok("detect counts a miss promoted from exposed to finding (MD1)",
       sorted(differential(_ctl, _mut)), ["x"])
    ok("detect does not count a demotion from finding to exposed",
       sorted(differential(_mut, _ctl)), [])
    _hc = {"x": {"hermit_superset": True, "hermit_findings": _ctl["x"]["findings"]}}
    _hm = {"x": {"hermit_superset": True, "hermit_findings": _mut["x"]["findings"]}}
    ok("the hermit tier counts a promotion too", sorted(hermit_differential(_hc, _hm)), ["x"])
    ok("the hermit tier does not count a demotion", sorted(hermit_differential(_hm, _hc)), [])
    ok("a certified miss under collapsed operands (#538) is exposed",
       kinds(dict(cons, unsat=[C]), classify=cj(collapsed_operands={"axioms": 1, "vacuous": 1}))
       [:1], [("unsat-MISSED", "exposed", C)])
    ok("a certified miss with no collapsed operands stays a finding",
       kinds(dict(cons, unsat=[C]), classify=cj(collapsed_operands={"axioms": 0, "vacuous": 0}))
       [:1], [("unsat-MISSED", "finding", C)])
    # hermit_superset: HermiT strictly containing Konclude is scored; anything else is not.
    def peers(kp, hp, ku=(), hu=(), kc=True, hc=True):
        mk = lambda c, ps, u: {"status": "ok", "consistent": c, "unsat": list(u),
                               "thing_equiv": [], "pairs": [list(x) for x in ps]}
        return {"konclude": mk(kc, kp, ku), "hermit": mk(hc, hp, hu)}
    ok("HermiT ⊋ Konclude pairs is scored against HermiT",
       hermit_superset(peers([], [(A, B)]))["pairs"], [[A, B]])
    ok("Konclude has a pair HermiT lacks: not scored",
       hermit_superset(peers([(A, C)], [(A, B)])), None)
    ok("HermiT inconsistent, Konclude consistent: scored as inconsistent",
       hermit_superset(peers([], [], hc=False)), {"consistent": False})
    ok("Konclude inconsistent, HermiT consistent: not scored",
       hermit_superset(peers([], [], kc=False)), None)
    ok("Konclude unsat HermiT lacks: not scored",
       hermit_superset(peers([], [], ku=[C])), None)
    ok("Konclude X ⊑ D with D HermiT-unsat and X not: not scored",
       hermit_superset(peers([(A, C)], [], hu=[C])), None)
    ok("Konclude ⊑ pair implied by HermiT's unsat subject: scored",
       hermit_superset(peers([(C, A)], [(A, B)], hu=[C])) is not None, True)
    ok("identical answers are not a strict superset", hermit_superset(peers([(A, B)], [(A, B)])),
       None)
    _kte = peers([], [], hu=[C]); _kte["konclude"]["thing_equiv"] = [C]
    ok("Konclude ⊤ where HermiT says unsat: not scored", hermit_superset(_kte), None)
    ok("a miss against the HermiT answer is scored like an agreed one",
       [x["kind"] for x in score(hermit_superset(peers([], [(A, B), (A, C)])), classes,
                                 {"classify": cj(direct_subsumptions=[[A, B]])})],
       ["pair-MISSED"])
    # data_zero spec stream (#363 after #590)
    P, Q = NS_GEN + "P", NS_GEN + "Q"
    zcls = {P, Q}

    def zj(**kw):
        j = {"consistent": True, "incomplete": False, "completeness_guaranteed": False,
             "unsatisfiable": [], "equivalent_groups": [], "direct_subsumptions": []}
        j.update(kw)
        return {"status": "ok", "json": j}
    sk = lambda fs: sorted((f["kind"], f["tier"], f["arm"]) for f in fs)
    S = lambda *a: score_spec(*a)[0]
    ok("spec: a ctl P ⊑ Q rustdl derives is a spec-FP",
       sk(S("z_points/ctl/double/0.0", {"classify": zj(direct_subsumptions=[[P, Q]])},
            zcls, lambda: True)), [("spec-FP", "finding", "classify")])
    ok("spec: a ctl P ⊑ Q rustdl does not derive is clean",
       S("z_points/ctl/double/0.0", {"classify": zj()}, zcls, lambda: True), [])
    ok("spec: a ctl consequence from an inconsistent random part is not a spec-FP",
       S("z_points/ctl/double/0.0", {"classify": zj(consistent=False)}, zcls,
         lambda: False), [])
    ok("spec: a ctl inconsistency the motif causes is a spec-FP",
       sk(S("z_func/ctl/double/0.0", {"classify": zj(consistent=False)}, zcls,
            lambda: True)), [("spec-FP", "finding", "classify")])
    ok("spec: an uncertified ent miss is exposed",
       sk(S("z_facet/ent/float/-0.0", {"classify": zj()}, zcls, lambda: True)),
       [("spec-MISSED", "exposed", "classify")])
    ok("spec: a certified ent miss is a finding",
       sk(S("z_facet/ent/float/0.0", {"classify": zj(completeness_guaranteed=True)},
            zcls, lambda: True)), [("spec-MISSED", "finding", "classify")])
    ok("spec: an ent consequence derived is clean",
       S("z_count/ent/double/0.0", {"classify": zj(unsatisfiable=[P])}, zcls,
         lambda: True), [])
    _kg = {"status": "ok", "json": {"consistent": True, "incomplete": False,
                                    "relies_on_trusted_consistency": False, "dropped": {}}}
    ok("spec: an ent inconsistency missed under the consistent gate is a finding",
       sk(S("z_func/ent/double/0.0", {"consistent": _kg}, zcls, lambda: True)),
       [("spec-MISSED", "finding", "consistent")])
    _kr = {"status": "ok", "json": dict(_kg["json"], data_case_split_risk=True)}
    ok("spec: ... and exposed under data_case_split_risk",
       sk(S("z_func/ent/double/0.0", {"consistent": _kr}, zcls, lambda: True)),
       [("spec-MISSED", "exposed", "consistent")])
    _sat = {"status": "ok", "json": {"answers": {P: "unsat", Q: "sat"}}}
    ok("spec: the sat arm is judged (a ctl P unsat there is a spec-FP)",
       sk(S("z_count/ctl/double/0.0", {SAT_ARM: _sat}, zcls, lambda: True)),
       [("spec-FP", "finding", SAT_ARM)])
    _rz = {"status": "ok", "json": {"consistent": False}}
    ok("spec: a realize-only inconsistency on a ctl KB motif is a spec-FP",
       sk(S("z_disjprop/ctl/float/0.0", {"realize": _rz}, zcls, lambda: True)),
       [("spec-FP", "finding", "realize")])
    ok("spec: a realize JSON without `consistent` reads as consistent (no spec-FP)",
       S("z_points/ctl/double/0.0", {"realize": {"status": "ok", "json": {"individuals": []}}},
         zcls, lambda: True), [])
    ok("spec: a --saturation-only miss is not scored",
       S("z_facet/ent/float/0.0", {"satonly": zj()}, zcls, lambda: True), [])
    ok("recheck: only an explicit consistent:false suppresses the spec-FP",
       [recheck_counts(a) for a in (
           {"status": "ok", "json": {"consistent": False}},
           {"status": "ok", "json": {"consistent": True}},
           {"status": "ok", "json": {}},
           {"status": "ok", "json": {"consistent": None}},
           {"status": "timeout"}, {"status": "fail", "json": {"consistent": False}})],
       [False, True, True, True, True, True])
    ok("spec: a classify JSON without `consistent` is not read as inconsistent",
       spec_derived("P ⊑ Q", {"unsatisfiable": [], "direct_subsumptions": [],
                              "equivalent_groups": []}, zcls), False)
    ok("spec: an explicit consistent:false still entails everything",
       spec_derived("P ⊑ Q", {"consistent": False}, zcls), True)
    ok("spec: an arm that failed is not judged",
       score_spec("z_points/ctl/double/0.0",
                  {"classify": {"status": "fail", "json": {"consistent": False}}}, zcls,
                  lambda: True), ([], set()))
    # Ownership (#646 review): exact (arm, witness), peers consistent, KB only on ent.
    _, jd = score_spec("z_points/ctl/double/0.0", {"classify": zj()}, zcls, lambda: True)
    own = lambda f, motif="z_points/ctl/double/0.0", jdg=jd, pc=True: spec_owned(
        f, jdg, motif, pc)
    ok("own: the exact spec witness on a judged arm",
       own({"arm": "classify", "witness": f"{P}|{Q}"}), True)
    ok("own: not a P witness that is not the consequence (pair-FP C1|P, unsat Q)",
       [own({"arm": "classify", "witness": f"{NS_GEN}C1|{P}"}),
        own({"arm": "classify", "witness": Q})], [False, False])
    ok("own: not an arm the spec did not judge",
       own({"arm": "realize", "witness": f"{P}|{Q}"}), False)
    ok("own: nothing when the peers call the KB inconsistent (case 31)",
       own({"arm": "classify", "witness": f"{P}|{Q}"}, pc=False), False)
    _, jk = score_spec("z_func/ctl/double/0.0", {"classify": zj(consistent=False)}, zcls,
                       lambda: False)
    ok("own: a ctl case's KB stays with the peers (a random-part inconsistency FP kept)",
       own({"arm": "classify", "witness": "KB"}, "z_func/ctl/double/0.0", jk), False)
    _, je = score_spec("z_func/ent/double/0.0", {"classify": zj(consistent=False)}, zcls,
                       lambda: True)
    ok("own: an ent KB motif's KB, peers consistent (double Functional with both zeros)",
       own({"arm": "classify", "witness": "KB"}, "z_func/ent/double/0.0", je), True)
    _sf = {"kind": "spec-FP", "tier": "finding", "witness": "P|Q", "arm": "classify"}
    ok("a peer-disagree case with a spec finding is a finding",
       bucket({"oracle": {"verdict": "peer-disagree"}, "arms": {}, "findings": [_sf],
               "spec_findings": [_sf]}), "finding")
    ok("a peer-disagree case without one keeps its verdict",
       bucket({"oracle": {"verdict": "peer-disagree"}, "arms": {}, "findings": [],
               "spec_findings": []}), "peer-disagree")
    ok("detect sees a spec finding in a peer-disagree case",
       sorted(differential({"x": {"oracle": {"verdict": "peer-disagree"}, "findings": [],
                                  "spec_findings": []}},
                           {"x": {"oracle": {"verdict": "peer-disagree"}, "findings": [_sf],
                                  "spec_findings": [_sf]}})), ["x"])
    ok("ZERO_SPLIT: a -0 value and a [0, 0] facet; not a +0 point, [0, 1] or a -0 bound",
       [bool(ZERO_SPLIT.search(s)) for s in (
           '"-0.0"^^xsd:double', 'xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive '
           '"-0.0"^^xsd:float', '"0.0"^^xsd:double',
           'xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive "1.0"^^xsd:float',
           'xsd:minExclusive "-0.0"^^xsd:double xsd:maxInclusive "1.0"^^xsd:double',
           'DataOneOf("-0.00"^^xsd:double)')],
       [True, True, False, False, False, True])
    # data_count (#363 after #647)
    ok("c_ motif parsing: shape, variant, spec by form",
       [zero_motif("c_unq_range/bool/ent"), zero_motif("c_xdt/abox/ctl"),
        zero_motif("c_qdisj/q3/ent"), count_form("c_pigeon/-/ent")],
       [("c_unq_range", "ent", "P unsat"), ("c_xdt", "ctl", "inconsistent"),
        ("c_qdisj", "ent", "P unsat"), None])
    _m = lambda kind, arm, w, tier="exposed": {"kind": kind, "tier": tier, "witness": w,
                                               "arm": arm}
    _r = {"findings": [_m("spec-MISSED", "classify", f"{P}|{Q}"),
                       _m("spec-MISSED", "consistent", "KB"),
                       _m("pair-MISSED", "classify", f"{NS_GEN}C1|{NS_GEN}C2"),
                       _m("spec-FP", "classify", f"{P}|{Q}", "finding")]}
    tag_known(_r, "c_pigeon/-/ent")
    ok("known: a miss on the motif witness, on a listed arm, is tagged; an unlisted arm, "
       "another witness and an FP are not",
       [f.get("known") for f in _r["findings"]], ["#645", None, None, None])
    _r2 = {"findings": [_m("spec-MISSED", "consistent", "KB"), _m("spec-MISSED", "classify", "KB")]}
    tag_known(_r2, "c_unq_abox/bool/ent")
    ok("known: c_unq_abox is residual on classify, not on consistent (#647 decides it)",
       [f.get("known") for f in _r2["findings"]], [None, "#645"])
    _r3 = {"findings": []}
    tag_known(_r3, "c_unq_range/bool/ent")
    ok("known: an untagged shape tags nothing", _r3["findings"], [])
    _r4 = {"findings": [_m("sat-MISSED", "sat", NS_GEN + "C0"),
                        _m("sat-FP", "sat", NS_GEN + "C1", "finding")]}
    tag_known(_r4, "c_xdt/abox/ent")
    ok("known: an inconsistency motif's per-class misses follow from it; its FPs do not",
       [f.get("known") for f in _r4["findings"]], ["#650", None])
    _r5 = {"findings": [_m("sat-MISSED", "sat", NS_GEN + "C0")]}
    tag_known(_r5, "c_pigeon/-/ent")
    ok("known: a TBox motif does not tag another class's miss",
       [f.get("known") for f in _r5["findings"]], [None])
    _r6 = {"findings": [_m("sat-MISSED", "sat", NS_GEN + "C0"), _m("spec-MISSED", "consistent", "KB")]}
    tag_known(_r6, "c_xdt/abox/ctl")
    ok("known: a ctl motif tags nothing, even an inconsistency shape's",
       [f.get("known") for f in _r6["findings"]], [None, None])
    _r7 = {"findings": [_m("consistency-MISSED", "classify", "KB"),
                        _m("pair-MISSED", "classify", f"{P}|{NS_GEN}C3"),
                        _m("unsat-MISSED", "classify", NS_GEN + "A")]}
    tag_known(_r7, "c_r_indirect/neg/ent")
    ok("known: a TBox motif tags motif-class witnesses only (not the KB, not P|C3)",
       [f.get("known") for f in _r7["findings"]], [None, None, "#645"])
    _kf = dict(_m("spec-MISSED", "classify", f"{P}|{Q}", "finding"), known="#650")
    ok("bucket: a known-only case is `known`, never `finding`",
       bucket({"oracle": {"verdict": "agree"}, "arms": {}, "findings": [_kf]}), "known")
    ok("bucket: a real finding beside a known one stays a finding",
       bucket({"oracle": {"verdict": "agree"}, "arms": {},
               "findings": [_kf, _m("unsat-FP", "classify", NS_GEN + "C1", "finding")]}),
       "finding")
    ok("bucket: a peer-disagree case with only a known spec finding keeps its verdict",
       bucket({"oracle": {"verdict": "peer-disagree"}, "arms": {}, "findings": [_kf],
               "spec_findings": [_kf]}), "peer-disagree")
    _, jc = score_spec("c_unq_range/bool/ctl", {"classify": zj()}, zcls, lambda: True)
    ok("data_count never owns a peer-scored FP",
       spec_owned({"kind": "unsat-FP", "arm": "classify", "witness": P}, jc,
                  "c_unq_range/bool/ctl", True), False)
    ok("label conflict: agreed peers contradicting the label (ent, P not unsat)",
       [label_conflict("c_unq_range/bool/ent", {"consistent": True, "unsat": []}),
        label_conflict("c_unq_range/bool/ent", {"consistent": True, "unsat": [P]}),
        label_conflict("c_qdisj/q1/ctl", {"consistent": True}),
        label_conflict("c_qdisj/q1/ent", {"consistent": True}),
        label_conflict("c_qdisj/q1/ctl", {"consistent": False}),
        label_conflict("c_pigeon/-/ctl", {"consistent": False})],
       [True, False, False, True, False, False])
    # order law (#363 after #630)
    def oj(**kw):
        j = {"consistent": True, "incomplete": False, "completeness_guaranteed": False,
             "trusted_sat_refutations": 0, "unsatisfiable": [], "equivalent_groups": [],
             "direct_subsumptions": []}
        j.update(kw)
        return {"status": "ok", "json": j}
    agree = {"verdict": "agree", "answer": {"consistent": True, "unsat": [],
                                            "thing_equiv": [], "pairs": [[A, B]]}}
    lk = lambda r: sorted((f["kind"], f["tier"], f["arm"]) for f in r[0])
    ok("order law: a one-sided pair the oracle refutes is an order-FP",
       lk(order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, C]]),
                                     "classify_gf0": oj()})),
       [("order-FP", "finding", "classify")])
    ok("order law: a one-sided confirmed pair, the other side uncertified, is exposed",
       lk(order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, B]]),
                                     "classify_gf0": oj()})),
       [("order-MISSED", "exposed", "classify_gf0")])
    ok("order law: ... and a finding when the missing side is certified with no trusted Sat",
       lk(order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, B]]),
                                     "classify_gf0": oj(completeness_guaranteed=True)})),
       [("order-MISSED", "finding", "classify_gf0")])
    ok("order law: with no agreed oracle a one-sided item is a lead",
       [len(x) for x in order_law({"verdict": "peer-disagree"}, classes,
                                  {"classify": oj(direct_subsumptions=[[A, C]]),
                                   "classify_gf0": oj()})[:2]], [0, 1])
    ok("order law: an incomplete side is not compared",
       order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, C]]),
                                  "classify_gf0": oj(incomplete=True)})[0], [])
    ok("order law: the A/A arm is counted apart, never tiered",
       [len(x) for x in order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, C]]),
                                                    "classify_aa": oj()})], [0, 0, 1])
    ok("order law: a one-sided inconsistency on `consistent` the oracle refutes is an order-FP",
       lk(order_law(agree, classes, {"consistent": {"status": "ok", "json": {"consistent": False}},
                                     "consistent_gf0": {"status": "ok", "json": {"consistent": True}}})),
       [("order-FP", "finding", "consistent")])
    inc = {"verdict": "agree", "answer": {"consistent": False, "unsat": [],
                                          "thing_equiv": [], "pairs": []}}
    ok("order law: a missed inconsistency is charged to the consistent side only",
       lk(order_law(inc, classes, {"classify": oj(direct_subsumptions=[[A, C]]),
                                   "classify_gf0": oj(consistent=False)})),
       [("order-MISSED", "exposed", "classify")])
    ok("order law: a pair the other side implies by an unsat subject is not one-sided",
       lk(order_law(agree, classes, {"classify": oj(direct_subsumptions=[[A, B]]),
                                     "classify_gf0": oj(unsatisfiable=[A])})),
       [("order-FP", "finding", "classify_gf0")])
    ok("order law: a one-sided `inconsistent` on the sat arm is compared (KB)",
       lk(order_law(agree, classes, {SAT_ARM: {"status": "ok", "json": {"answers": {A: "sat", B: "sat"}}},
                                     "sat_gf0": {"status": "ok", "json": {"answers": {A: "inconsistent", B: "inconsistent"}}}})),
       [("order-FP", "finding", "sat_gf0")])
    ok("order law: a consistent side with refused wedge clauses is not certified",
       lk(order_law(inc, classes, {"consistent": {"status": "ok", "json": {"consistent": True, "wedge_clauses_refused": 3}},
                                   "consistent_gf0": {"status": "ok", "json": {"consistent": False}}})),
       [("order-MISSED", "exposed", "consistent")])
    typed = dict(agree, types={"verdict": "agree", "types": {"i1": [A]}})
    ok("order law: a type on an individual the oracle does not type is a lead, not an FP",
       [len(x) for x in order_law(typed, classes, {
           "realize": {"status": "ok", "json": {"consistent": True, "individuals": [{"iri": "i2", "types": [B]}]}},
           "realize_gf0": {"status": "ok", "json": {"consistent": True, "individuals": []}}})[:2]], [0, 1])
    ok("order law: a pair elided as implied is still an order-FP of its own side if refuted",
       lk(order_law(agree, classes, {"classify": oj(unsatisfiable=[A]),
                                     "classify_gf0": oj(direct_subsumptions=[[A, C]])})),
       [("order-FP", "finding", "classify"), ("order-FP", "finding", "classify_gf0")])
    ok("order law: the sat arm compares definite answers only",
       lk(order_law(agree, classes, {SAT_ARM: {"status": "ok", "json": {"answers": {A: "unsat", B: "timeout"}}},
                                     "sat_gf0": {"status": "ok", "json": {"answers": {A: "sat", B: "unsat"}}}})),
       [("order-FP", "finding", SAT_ARM)])
    # #741 review: HermiT inverts ≤n/=n over a DataIntersectionOf, so a single-oracle profile
    # shows HermiT only named intersections (`oracle.name_intersections`).
    src = ("Ontology(<urn:t>\nSubClassOf(:A DataMaxCardinality(1 :p DataIntersectionOf("
           "DatatypeRestriction(xsd:string xsd:pattern \"a+\") DataIntersectionOf(xsd:string "
           "DatatypeRestriction(xsd:string xsd:pattern \"[ab]+\")))))\n)\n")
    named, k = orc.name_intersections(src)
    ok("name_intersections names every intersection, innermost first",
       (k, named.count("DataIntersectionOf("), named.count("DatatypeDefinition("),
        "DataMaxCardinality(1 :p <urn:rustdl:gen-oracle#DX1>)" in named), (2, 2, 2, True))
    ok("name_intersections leaves a file without one byte-identical",
       orc.name_intersections("Ontology(<urn:t>\n)\n"), ("Ontology(<urn:t>\n)\n", 0))
    print(f"run self-test: {'all ok' if not fails else f'{fails} FAILED'}")
    return 1 if fails else 0


def main():
    if "--self-test" in sys.argv:
        return self_test()
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("gen")
    p.add_argument("--seed", type=int, required=True)
    p.add_argument("--n", type=int, required=True)
    p.add_argument("--start", type=int, default=0)
    p.add_argument("--cases", required=True)
    p.add_argument("--profile", default="default")
    p = sub.add_parser("run")
    p.add_argument("--cases", required=True)
    p.add_argument("--bin", required=True)
    p.add_argument("--tag", required=True)
    p.add_argument("--out", required=True)
    p.add_argument("--env", action="append")
    p.add_argument("--first", type=int)
    p.add_argument("--cores", default="92,93,94")
    p.add_argument("--oracle-cache", required=True)
    p.add_argument("--realize", action="store_true",
                   help="add the realize arms; the peers classify the N_x-augmented file")
    p.add_argument("--order", action="store_true",
                   help="rerun the arms with RUSTDL_WEDGE_NOMINAL_GEN_FIRST=0 (and classify "
                        "once more on the default) and score the order law (#630)")
    p.add_argument("--sat", action="store_true",
                   help="add the per-class `sat` arm (the per-query surface)")
    p = sub.add_parser("report")
    p.add_argument("--out", required=True)
    p.add_argument("--tag", required=True)
    p.add_argument("--first", type=int)
    p = sub.add_parser("retag")
    p.add_argument("--out", required=True)
    p.add_argument("--tag", required=True)
    p = sub.add_parser("resides")
    p.add_argument("--out", required=True)
    p.add_argument("--tag", required=True)
    p.add_argument("--oracle-cache", required=True)
    p = sub.add_parser("detect")
    p.add_argument("--out", required=True)
    p.add_argument("--control", required=True)
    p.add_argument("--mutant", required=True)
    p.add_argument("--first", type=int)
    a = ap.parse_args()
    return {"gen": cmd_gen, "run": cmd_run, "report": cmd_report, "detect": cmd_detect,
            "resides": cmd_resides, "retag": cmd_retag}[a.cmd](a)


if __name__ == "__main__":
    sys.exit(main())
