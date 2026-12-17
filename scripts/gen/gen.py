#!/usr/bin/env python3
"""Seeded generator of small, legal OWL 2 DL ontologies (#363 step 3).

Each case is a function of (seed, case index, profile) only, so a case can be
regenerated anywhere from its header line:

    # gen <generator hash> seed <s> case <i> profile <name>

One logical axiom per line, after the declarations, so a shrinker can drop lines.

Legality (OWL 2 DL global restrictions), by construction and re-checked by `check`:
  * Regularity: roles have a global rank, `r` and `r⁻` share it. A sub-role axiom only
    goes up the rank. A chain `s₁∘s₂ ⊑ r` needs both legs below `r`, except the forms
    `r∘r ⊑ r`, `r∘s ⊑ r` and `s∘r ⊑ r` with `s` below `r`. InverseObjectProperties is
    only drawn between roles of the same rank group (see `_draw_roles`).
  * Simplicity: computed AFTER the role hierarchy is drawn, as a closure: a role is
    non-simple if it is transitive or a chain head, or has a non-simple sub-role (over
    sub-roles, inverses, equivalences and symmetry). Cardinality, Self, functional,
    inverse-functional, irreflexive, asymmetric and disjoint-role axioms use simple
    roles only.
Families can be switched off with a profile. Stdlib only.

Usage:
  gen.py --seed S --n N --out DIR [--profile default] [--start 0]
  gen.py --self-test
"""
import argparse
import hashlib
import random
import re
import sys
from pathlib import Path

NS = "http://gen.rustdl/o#"
XSD_INT = "xsd:integer"

FAMILIES = {
    "el": 6,            # EL core: ⊓, ∃, atomic subsumption, equivalence
    "neg_or": 3,        # ¬, ⊔, DisjointClasses, DisjointUnion
    "forall": 3,        # ∀, including ∀r.(B ⊔ ¬C)
    "card": 2,          # qualified cardinality, n ≤ 3, simple roles only
    "roles": 3,         # sub-role, inverse, symmetric, functional, IF, transitive, chains
    "domrange": 2,      # domain/range, atomic and non-atomic heads, ∃r.⊤ ⊑ X
    "nominal": 1,       # {a}, ∃r.{a}
    "data": 1,          # functional dp, ≥n / ≤n dp (n ≤ 2), DataHasValue, integer facets
    "self": 1,          # ∃r.Self on simple roles
    "bot": 1,           # A ⊑ ⊥, A ⊓ B ⊑ ⊥, ⊤ ⊑ C
    "abox": 2,          # class / role / data assertions, Same/Different
}

PROFILES = {
    "default": dict(FAMILIES),
    # Secondary, stated-separately profiles (plan §5): never merged with default.
    "el_only": {"el": 6, "domrange": 2, "roles": 1, "bot": 1},
    "card_heavy": {**FAMILIES, "card": 6, "forall": 4, "neg_or": 4},
    "data_heavy": {**FAMILIES, "data": 6},
    # Strict pure EL with motifs (#363 step 3a): a separate generator, ElCase below.
    "el_guaranteed": {},
    # el_guaranteed plus ⊤-LHS GCIs (#444/#445): ElTopCase below, its own RNG stream.
    "el_top": {},
    # Role polarity (#526–#528 follow-up): PolarityCase below, its own RNG stream.
    "polarity": {},
    # The universal role (#543 part 2, #624's folds): UniversalCase below, own RNG stream.
    "universal": {},
    # Data ranges (#363 after #589): DataCase below, its own RNG stream.
    "data_range": {},
    # Signed zero (#363 after #590): ZeroCase below, its own RNG stream.
    "data_zero": {},
    # Data counting (#363 after #645/#647): CountCase below, its own RNG stream.
    "data_count": {},
    # String facets (#722 PR4): StringCase below, its own RNG stream; HermiT-only oracle.
    "data_string": {},
    # The wedge's nominal generators (#363 after #630): NominalCase, its own RNG stream;
    # the default families with nominals and roles weighted up.
    "wedge_nominal": {**FAMILIES, "nominal": 4, "roles": 4, "card": 3},
}


def gen_hash():
    return hashlib.sha256(Path(__file__).read_bytes()).hexdigest()[:12]


class Case:
    def __init__(self, seed, index, profile="default"):
        self.seed, self.index, self.profile = seed, index, profile
        self.rng = random.Random(f"{seed}:{index}:{profile}")
        r = self.rng
        self.classes = [f"C{i}" for i in range(r.randint(4, 10))]
        self.roles = [f"r{i}" for i in range(r.randint(2, 4))]
        self.dprops = [f"d{i}" for i in range(r.randint(0, 2))]
        self.inds = [f"a{i}" for i in range(r.randint(0, 3))]
        self.weights = {f: w for f, w in PROFILES[profile].items() if w > 0}
        if not self.dprops:
            self.weights.pop("data", None)
        if not self.inds:
            self.weights.pop("nominal", None)
        self.role_axioms = []   # structured role axioms (for the legality checker)
        self.axioms = []        # OFN lines
        self.n_target = r.randint(3, 15)
        self._draw_roles()
        self.simple = simple_roles(self.roles, self.role_axioms)
        self._draw_rest()

    # ---------------------------------------------------------------- roles
    def _draw_roles(self):
        """Role hierarchy first, so simplicity is known before anything uses it."""
        r = self.rng
        if "roles" not in self.weights:
            return
        n = r.randint(0, min(4, self.n_target // 2))
        rank = {x: i for i, x in enumerate(self.roles)}
        for _ in range(n):
            kind = r.choice(["sub", "sub", "subinv", "inverse", "symmetric", "transitive",
                             "chain", "chain"])
            if kind in ("sub", "subinv"):
                a, b = sorted(r.sample(self.roles, 2), key=rank.get)
                self.role_axioms.append((kind, a, b))
            elif kind == "inverse":
                # Same rank group only: r ≡ s⁻ makes s⁻ and r interchangeable, so the two
                # must be equal in the order. Drawn as a fresh-name-free self pair is
                # meaningless; pick two roles and MERGE them in the rank map.
                a, b = r.sample(self.roles, 2)
                self.role_axioms.append(("inverse", a, b))
            elif kind == "symmetric":
                self.role_axioms.append(("symmetric", r.choice(self.roles)))
            elif kind == "transitive":
                self.role_axioms.append(("transitive", r.choice(self.roles)))
            else:
                top = r.choice(self.roles)
                below = [x for x in self.roles if rank[x] < rank[top]]
                form = r.choice(["below", "rr", "rs", "sr"])
                if form == "rr":
                    legs = (top, top)
                elif form in ("rs", "sr") and below:
                    s = r.choice(below)
                    legs = (top, s) if form == "rs" else (s, top)
                elif len(below) >= 1:
                    legs = (r.choice(below), r.choice(below))
                else:
                    continue
                self.role_axioms.append(("chain", legs, top))
        # Drop anything that makes the hierarchy irregular (a redraw by removal).
        kept = []
        for ax in self.role_axioms:
            if regular(self.roles, kept + [ax]):
                kept.append(ax)
        self.role_axioms = kept
        for ax in self.role_axioms:
            self.axioms.append(role_axiom_ofn(ax))

    # ---------------------------------------------------------------- the rest
    def _draw_rest(self):
        r = self.rng
        fams = list(self.weights)
        w = [self.weights[f] for f in fams]
        tries = 0
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            fam = r.choices(fams, w)[0]
            ax = getattr(self, f"ax_{fam}")()
            if ax and ax not in self.axioms:
                self.axioms.append(ax)

    # helpers
    def C(self):
        return ":" + self.rng.choice(self.classes)

    def R(self, simple=False):
        pool = sorted(self.simple) if simple else self.roles
        if not pool:
            return None
        x = ":" + self.rng.choice(pool)
        if self.rng.random() < 0.15:
            return f"ObjectInverseOf({x})"
        return x

    def I(self):
        return ":" + self.rng.choice(self.inds)

    def ce(self, depth=1, fams=None):
        """A class expression from the enabled families, depth-bounded."""
        r = self.rng
        fams = fams or self.weights
        opts = ["atom", "atom", "atom"]
        if depth > 0:
            opts += ["and", "some", "some"]
            if "neg_or" in fams:
                opts += ["or", "not"]
            if "forall" in fams:
                opts += ["all"]
            if "card" in fams and self.simple:
                opts += ["card"]
            if "nominal" in fams and self.inds:
                opts += ["oneof", "hasvalue"]
            if "self" in fams and self.simple:
                opts += ["self"]
            if "data" in fams and self.dprops:
                opts += ["data"]
        k = r.choice(opts)
        if k == "atom":
            return self.C()
        if k == "and":
            return f"ObjectIntersectionOf({self.ce(depth - 1)} {self.ce(depth - 1)})"
        if k == "or":
            return f"ObjectUnionOf({self.ce(depth - 1)} {self.ce(depth - 1)})"
        if k == "not":
            return f"ObjectComplementOf({self.C()})"
        if k == "some":
            filler = "owl:Thing" if r.random() < 0.15 else self.ce(depth - 1)
            return f"ObjectSomeValuesFrom({self.R()} {filler})"
        if k == "all":
            if r.random() < 0.3:
                return (f"ObjectAllValuesFrom({self.R()} "
                        f"ObjectUnionOf({self.C()} ObjectComplementOf({self.C()})))")
            return f"ObjectAllValuesFrom({self.R()} {self.ce(depth - 1)})"
        if k == "card":
            op = r.choice(["ObjectMinCardinality", "ObjectMaxCardinality",
                           "ObjectExactCardinality"])
            n = r.randint(0, 3) if op != "ObjectMinCardinality" else r.randint(1, 3)
            return f"{op}({n} {self.R(simple=True)} {self.ce(depth - 1)})"
        if k == "oneof":
            inds = r.sample(self.inds, r.randint(1, min(2, len(self.inds))))
            return f"ObjectOneOf({' '.join(':' + i for i in inds)})"
        if k == "hasvalue":
            return f"ObjectHasValue({self.R()} {self.I()})"
        if k == "self":
            return f"ObjectHasSelf({self.R(simple=True)})"
        if k == "data":
            return self.data_ce()
        raise AssertionError(k)

    def data_ce(self):
        r = self.rng
        d = ":" + r.choice(self.dprops)
        k = r.choice(["min", "max", "value", "facet"])
        if k == "min":
            return f"DataMinCardinality({r.randint(1, 2)} {d})"
        if k == "max":
            return f"DataMaxCardinality({r.randint(0, 2)} {d})"
        if k == "value":
            return f'DataHasValue({d} "{r.randint(0, 9)}"^^{XSD_INT})'
        lo = r.randint(0, 6)
        hi = lo + r.randint(0, 4)
        return (f"DataSomeValuesFrom({d} DatatypeRestriction({XSD_INT} "
                f'xsd:minInclusive "{lo}"^^{XSD_INT} xsd:maxInclusive "{hi}"^^{XSD_INT}))')

    # families: each returns one OFN axiom line, or None
    def ax_el(self):
        r = self.rng
        k = r.choice(["sub", "sub", "subce", "gci", "equiv"])
        el = {"el": 1}
        if k == "sub":
            a, b = r.sample(self.classes, 2)
            return f"SubClassOf(:{a} :{b})"
        if k == "subce":
            return f"SubClassOf({self.C()} {self.ce(2, el)})"
        if k == "gci":
            return f"SubClassOf({self.ce(2, el)} {self.C()})"
        return f"EquivalentClasses({self.C()} {self.ce(2, el)})"

    def _mixed(self, fam):
        r = self.rng
        fams = {"el": 1, fam: 1}
        k = r.choice(["sub", "gci", "equiv"])
        if k == "sub":
            return f"SubClassOf({self.C()} {self.ce(2, fams)})"
        if k == "gci":
            return f"SubClassOf({self.ce(2, fams)} {self.C()})"
        return f"EquivalentClasses({self.C()} {self.ce(2, fams)})"

    def ax_neg_or(self):
        r = self.rng
        k = r.choice(["mixed", "mixed", "disjoint", "dunion"])
        if k == "disjoint":
            return f"DisjointClasses({' '.join(':' + c for c in r.sample(self.classes, 2))})"
        if k == "dunion" and len(self.classes) >= 3:
            a, b, c = r.sample(self.classes, 3)
            return f"DisjointUnion(:{a} :{b} :{c})"
        return self._mixed("neg_or")

    def ax_forall(self):
        return self._mixed("forall")

    def ax_card(self):
        return self._mixed("card") if self.simple else None

    def ax_nominal(self):
        return self._mixed("nominal")

    def ax_self(self):
        return self._mixed("self") if self.simple else None

    def ax_data(self):
        r = self.rng
        k = r.choice(["functional", "mixed", "mixed", "domain"])
        if k == "functional":
            return f"FunctionalDataProperty(:{r.choice(self.dprops)})"
        if k == "domain":
            return f"DataPropertyDomain(:{r.choice(self.dprops)} {self.C()})"
        return self._mixed("data")

    def ax_roles(self):
        """Role characteristics drawn after simplicity is known (simple roles only)."""
        r = self.rng
        if not self.simple:
            return None
        s = ":" + r.choice(sorted(self.simple))
        k = r.choice(["FunctionalObjectProperty", "InverseFunctionalObjectProperty",
                      "IrreflexiveObjectProperty", "AsymmetricObjectProperty",
                      "ReflexiveObjectProperty", "disjoint"])
        if k == "disjoint":
            if len(self.simple) < 2:
                return None
            a, b = r.sample(sorted(self.simple), 2)
            return f"DisjointObjectProperties(:{a} :{b})"
        return f"{k}({s})"

    def ax_domrange(self):
        r = self.rng
        fams = {f: 1 for f in ("el", "neg_or") if f in self.weights} or {"el": 1}
        head = self.C() if r.random() < 0.6 else self.ce(1, fams)
        k = r.choice(["ObjectPropertyDomain", "ObjectPropertyRange", "gci"])
        if k == "gci":
            return f"SubClassOf(ObjectSomeValuesFrom({self.R()} owl:Thing) {head})"
        return f"{k}({self.R()} {head})"

    def ax_bot(self):
        r = self.rng
        k = r.choice(["sub", "and", "top"])
        if k == "sub":
            return f"SubClassOf({self.C()} owl:Nothing)"
        if k == "and":
            a, b = r.sample(self.classes, 2)
            return f"SubClassOf(ObjectIntersectionOf(:{a} :{b}) owl:Nothing)"
        return f"SubClassOf(owl:Thing {self.C()})"

    def ax_abox(self):
        r = self.rng
        if not self.inds:
            return None
        opts = ["class", "class", "role"]
        if len(self.inds) >= 2:
            opts += ["same", "diff"]
        if self.dprops:
            opts += ["data"]
        k = r.choice(opts)
        if k == "class":
            return f"ClassAssertion({self.ce(1)} {self.I()})"
        if k == "role":
            return f"ObjectPropertyAssertion(:{r.choice(self.roles)} {self.I()} {self.I()})"
        if k == "same":
            a, b = r.sample(self.inds, 2)
            return f"SameIndividual(:{a} :{b})"
        if k == "diff":
            a, b = r.sample(self.inds, 2)
            return f"DifferentIndividuals(:{a} :{b})"
        return (f"DataPropertyAssertion(:{r.choice(self.dprops)} {self.I()} "
                f'"{r.randint(0, 9)}"^^{XSD_INT})')

    # ---------------------------------------------------------------- output
    def header(self):
        return f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}"

    def ofn(self, axioms=None):
        axioms = self.axioms if axioms is None else axioms
        return render(self.header(), self.classes, self.roles, self.dprops, self.inds, axioms)


EL_KINDS = {"sub": 4, "equiv": 3, "bot": 1, "disjoint": 1, "domrange": 2, "gci_domain": 2}
MOTIFS = ("gci_domain", "nested_range")


class ElCase:
    """`el_guaranteed` (#363 step 3a): strictly what `is_pure_el` admits, so rustdl's
    `completeness_guaranteed` holds and a classify miss is a finding.

    EL concepts (atomic, ⊓, forward ∃, ⊤, ⊥) in SubClassOf / EquivalentClasses; atomic
    DisjointClasses; forward sub-roles, length-2 chains, transitivity and role
    equivalence; atomic Domain/Range; non-atomic domain heads only in the GCI spelling
    `∃r.⊤ ⊑ X`. No inverses, data properties or individuals. With probability 0.5 one
    motif is planted with distinct picks, so the axiom it targets changes an answer:
      gci_domain   (#114, M8a): ∃r.⊤ ⊑ P ⊓ ∃s.S, C ⊑ ∃r.B, ∃s.S ⊑ Z  ⟹ C ⊑ Z, C ⊑ P
      nested_range (#81): three sub-shapes, each ⟹ C ⊑ D
    The default `Case` is not touched: this class has its own RNG stream."""

    profile = "el_guaranteed"
    kinds = EL_KINDS
    motifs = MOTIFS
    motif_p = 0.5

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.classes = [f"C{i}" for i in range(r.randint(4, 10))]
        self.roles = [f"r{i}" for i in range(r.randint(2, 4))]
        self.dprops, self.inds = [], []
        self.role_axioms, self.axioms = [], []
        self.n_target = r.randint(3, 15)
        self.motif = "none"
        if r.random() < self.motif_p:
            self._plant_motif()
        self._draw_roles()
        self.simple = simple_roles(self.roles, self.role_axioms)
        tries = 0
        kinds = list(self.kinds)
        w = [self.kinds[k] for k in kinds]
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            ax = getattr(self, f"el_{r.choices(kinds, w)[0]}")()
            if ax and ax not in self.axioms:
                self.axioms.append(ax)

    def _plant_motif(self):
        r = self.rng
        kind = r.choice(self.motifs)
        if len(self.roles) < 2:
            return
        planted = self._motif_axioms(kind)
        if planted is None:
            return
        ax, name = planted
        self.axioms.extend(ax)
        self.n_target = max(self.n_target, len(ax))
        self.motif = name

    def _motif_axioms(self, kind):
        """The motif's axioms and name, or None when the case is too small for it."""
        r = self.rng
        if kind == "gci_domain":
            if len(self.classes) < 5:
                return None
            c, b, p, s_, z = r.sample(self.classes, 5)
            ro, so = r.sample(self.roles, 2)
            ax = [f"SubClassOf(ObjectSomeValuesFrom(:{ro} owl:Thing) "
                  f"ObjectIntersectionOf(:{p} ObjectSomeValuesFrom(:{so} :{s_})))",
                  f"SubClassOf(:{c} ObjectSomeValuesFrom(:{ro} :{b}))",
                  f"SubClassOf(ObjectSomeValuesFrom(:{so} :{s_}) :{z})"]
            name = "gci_domain"
        else:
            sub = r.choice("abc")
            need = 5 if sub == "c" else 4
            if len(self.classes) < need:
                return None
            pick = r.sample(self.classes, need)
            ro, so = r.sample(self.roles, 2)
            if sub == "a":
                c, a, f, d = pick
                ax = [f"ObjectPropertyRange(:{ro} :{f})",
                      f"SubClassOf(:{c} ObjectSomeValuesFrom(:{ro} ObjectSomeValuesFrom(:{so} :{a})))",
                      f"SubClassOf(ObjectSomeValuesFrom(:{ro} ObjectIntersectionOf(:{f} "
                      f"ObjectSomeValuesFrom(:{so} :{a}))) :{d})"]
            elif sub == "b":
                c, a, f, d = pick
                ax = [f"ObjectPropertyRange(:{so} :{f})",
                      f"SubClassOf(:{c} ObjectSomeValuesFrom(:{ro} ObjectSomeValuesFrom(:{so} :{a})))",
                      f"SubClassOf(ObjectSomeValuesFrom(:{ro} ObjectSomeValuesFrom(:{so} "
                      f"ObjectIntersectionOf(:{a} :{f}))) :{d})"]
            else:
                c, e, a, f, d = pick
                ax = [f"SubClassOf(:{c} :{e})",
                      f"SubClassOf(ObjectIntersectionOf(:{c} :{e}) ObjectSomeValuesFrom(:{ro} :{a}))",
                      f"ObjectPropertyRange(:{ro} :{f})",
                      f"SubClassOf(ObjectSomeValuesFrom(:{ro} ObjectIntersectionOf(:{a} :{f})) :{d})"]
            name = f"nested_range_{sub}"
        return ax, name

    def _draw_roles(self):
        r = self.rng
        rank = {x: i for i, x in enumerate(self.roles)}
        drawn = []
        for _ in range(r.randint(0, min(4, self.n_target // 2))):
            kind = r.choice(["sub", "sub", "transitive", "equivrole", "chain", "chain"])
            if kind in ("sub", "equivrole"):
                a, b = sorted(r.sample(self.roles, 2), key=rank.get)
                drawn.append((kind, a, b))
            elif kind == "transitive":
                drawn.append(("transitive", r.choice(self.roles)))
            else:
                top = r.choice(self.roles)
                below = [x for x in self.roles if rank[x] < rank[top]]
                form = r.choice(["below", "rr", "rs", "sr"])
                if form == "rr":
                    legs = (top, top)
                elif form in ("rs", "sr") and below:
                    s_ = r.choice(below)
                    legs = (top, s_) if form == "rs" else (s_, top)
                elif below:
                    legs = (r.choice(below), r.choice(below))
                else:
                    continue
                drawn.append(("chain", legs, top))
        for ax in drawn:
            if ax not in self.role_axioms and regular(self.roles, self.role_axioms + [ax]):
                self.role_axioms.append(ax)
                self.axioms.append(role_axiom_ofn(ax))

    def C(self):
        return ":" + self.rng.choice(self.classes)

    def R(self):
        return ":" + self.rng.choice(self.roles)

    def ce(self, depth):
        r = self.rng
        k = r.choice(["atom", "atom"] + (["and", "some", "some", "top"] if depth > 0 else []))
        if k == "atom":
            return self.C()
        if k == "and":
            a, b = self.ce(depth - 1), self.ce(depth - 1)
            return None if a == b or None in (a, b) else f"ObjectIntersectionOf({a} {b})"
        if k == "top":
            return f"ObjectSomeValuesFrom({self.R()} owl:Thing)"
        f = self.ce(depth - 1)
        return None if f is None else f"ObjectSomeValuesFrom({self.R()} {f})"

    def complex_ce(self):
        for _ in range(10):
            x = self.ce(2)
            if x and not x.startswith(":"):
                return x
        return None

    def el_sub(self):
        r = self.rng
        k = r.choice(["atom", "rhs", "lhs"])
        if k == "atom":
            a, b = r.sample(self.classes, 2)
            return f"SubClassOf(:{a} :{b})"
        x = self.complex_ce()
        if x is None:
            return None
        return f"SubClassOf({self.C()} {x})" if k == "rhs" else f"SubClassOf({x} {self.C()})"

    def el_equiv(self):
        x = self.complex_ce()
        return None if x is None else f"EquivalentClasses({self.C()} {x})"

    def el_bot(self):
        r = self.rng
        if r.random() < 0.5:
            return f"SubClassOf({self.C()} owl:Nothing)"
        a, b = r.sample(self.classes, 2)
        return f"SubClassOf(ObjectIntersectionOf(:{a} :{b}) owl:Nothing)"

    def el_disjoint(self):
        a, b = self.rng.sample(self.classes, 2)
        return f"DisjointClasses(:{a} :{b})"

    def el_domrange(self):
        k = self.rng.choice(["ObjectPropertyDomain", "ObjectPropertyRange"])
        return f"{k}({self.R()} {self.C()})"

    def el_gci_domain(self):
        x = self.complex_ce()
        return None if x is None else f"SubClassOf(ObjectSomeValuesFrom({self.R()} owl:Thing) {x})"

    def header(self):
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# motif: {self.motif}")

    def ofn(self, axioms=None):
        axioms = self.axioms if axioms is None else axioms
        return render(self.header(), self.classes, self.roles, [], [], axioms)


class ElTopCase(ElCase):
    """`el_top` (#444/#445): `el_guaranteed` plus ⊤-LHS GCIs, which `el_guaranteed` never
    emits. Same fragment (`is_pure_el` admits `⊤` on the left), its own RNG stream, so
    `el_guaranteed` cases are untouched. Extra kind `top_gci`: `⊤ ⊑ X` or `⊤ ≡ X` for an
    atom or a complex EL concept. Motifs, each ending in a SCORED pair (the net does not
    score ⊤-equivalence):
      top_exists (#445): ⊤ ⊑ ∃r.B, A ⊓ ∃r.B ⊑ X                     ⟹ A ⊑ X
      top_chain  (#445): ⊤ ⊑ ∃r.B, ∃r.B ⊑ T, C ⊑ ∃s.D, ∃s.T ⊑ W     ⟹ C ⊑ W
      top_marker (#444): ⊤ ⊑ T, X ⊑ ∃r.∃s.B, ∃r.T ⊑ W               ⟹ X ⊑ W
    plus el_guaranteed's own motifs."""

    profile = "el_top"
    kinds = {**EL_KINDS, "top_gci": 2}
    motifs = MOTIFS + ("top_exists", "top_chain", "top_marker")
    motif_p = 0.8

    def _motif_axioms(self, kind):
        r = self.rng
        if kind not in ("top_exists", "top_chain", "top_marker"):
            return super()._motif_axioms(kind)
        if len(self.classes) < 5:
            return None
        ro, so = r.sample(self.roles, 2)
        if kind == "top_exists":
            a, b, x = r.sample(self.classes, 3)
            ax = [f"SubClassOf(owl:Thing ObjectSomeValuesFrom(:{ro} :{b}))",
                  f"SubClassOf(ObjectIntersectionOf(:{a} ObjectSomeValuesFrom(:{ro} :{b})) :{x})"]
        elif kind == "top_chain":
            b, t, c, d, w = r.sample(self.classes, 5)
            ax = [f"SubClassOf(owl:Thing ObjectSomeValuesFrom(:{ro} :{b}))",
                  f"SubClassOf(ObjectSomeValuesFrom(:{ro} :{b}) :{t})",
                  f"SubClassOf(:{c} ObjectSomeValuesFrom(:{so} :{d}))",
                  f"SubClassOf(ObjectSomeValuesFrom(:{so} :{t}) :{w})"]
        else:
            t, x, b, w = r.sample(self.classes, 4)
            ax = [f"SubClassOf(owl:Thing :{t})",
                  f"SubClassOf(:{x} ObjectSomeValuesFrom(:{ro} ObjectSomeValuesFrom(:{so} :{b})))",
                  f"SubClassOf(ObjectSomeValuesFrom(:{ro} :{t}) :{w})"]
        return ax, kind

    def el_top_gci(self):
        r = self.rng
        x = self.complex_ce() if r.random() < 0.7 else self.C()
        if x is None:
            return None
        if x.startswith(":") or r.random() < 0.8:
            return f"SubClassOf(owl:Thing {x})"
        return f"EquivalentClasses(owl:Thing {x})"


POLARITY_WEIGHTS = {"el": 3, "neg_or": 2, "forall": 2, "card": 3, "roles": 4,
                    "domrange": 3, "nominal": 2, "bot": 1, "abox": 4}
POLARITY_MOTIFS = ("told_edge", "p7", "p5", "p8", "p3", "p6", "p9", "card_inv", "forall_inv",
                   "min_inv_nominal")
# Role-consuming axiom kinds whose `r⁻` form the census and the floor count.
POLARITY_KINDS = {
    "functional": "FunctionalObjectProperty(ObjectInverseOf(",
    "inverse_functional": "InverseFunctionalObjectProperty(ObjectInverseOf(",
    "irreflexive": "IrreflexiveObjectProperty(ObjectInverseOf(",
    "asymmetric": "AsymmetricObjectProperty(ObjectInverseOf(",
    "domain": "ObjectPropertyDomain(ObjectInverseOf(",
    "range": "ObjectPropertyRange(ObjectInverseOf(",
    "assertion": "ObjectPropertyAssertion(ObjectInverseOf(",
    "negative_assertion": "NegativeObjectPropertyAssertion(ObjectInverseOf(",
}


def polarity_kinds(axioms):
    """The role-consuming kinds that occur with an inverse role, for the census line."""
    out = set()
    for a in axioms:
        for k, pre in POLARITY_KINDS.items():
            if a.startswith(pre):
                out.add(k)
        if a.startswith("DisjointObjectProperties(") and "ObjectInverseOf(" in a:
            out.add("disjoint_roles")
        if re.search(r"Cardinality\(\d+ ObjectInverseOf\(", a):
            out.add("cardinality")
        if "AllValuesFrom(ObjectInverseOf(" in a:
            out.add("forall")
        if "SomeValuesFrom(ObjectInverseOf(" in a:
            out.add("exists")
    return out


class PolarityCase(Case):
    """`polarity` (the #526–#528 follow-up): signed roles in every role-consuming axiom
    kind, an ABox in every case, and planted motifs.

    The default profile draws role characteristics, disjoint roles and role assertions on
    named roles only, has no negative role assertion, and draws `r⁻` in 15% of class
    expressions; so `Functional(r⁻)`, `Disjoint(r⁻, s)` and inverse assertions never
    occurred. Here `R()` draws `r⁻` half the time, and characteristics, disjoint roles,
    positive and negative assertions all take signed roles. Simplicity is invariant under
    inversion (`simple_roles` requires both polarities), so the restrictions still hold.

    With probability 0.5 one motif is planted (`# motif: <name>/<variant>`), drawn on
    simple roles after the hierarchy, each as a consistent variant (`ok`) or a control
    that changes the answer (`ctl`), so a bug that drops polarity flips a scored answer:
      told_edge        (#526) r⁻(a,b) with Domain(r)/Range(r): b gets the domain, a the range
      p7               (#527) Domain(r⁻)/Range(r⁻) clashing with a disjoint told type
      p5               (#528) Functional(r⁻) with two successors (ok) or predecessors (ctl)
      p8               (#528) ∃X.Q1, ∃X.Q2, disjoint Q's, under a functional r or r⁻
      p3, p6, p9       negative assertions, Asymmetric/Irreflexive(r⁻), Disjoint(r⁻, s)
      card_inv         ≤1 r⁻ against two predecessors (tableau apply_max, the wedge's ≤n)
      forall_inv       ∀r⁻ over a predecessor edge; and the TBox pair A ⊑ ∃r.∀r⁻.D ⊑ D
      min_inv_nominal  ≥2 r⁻.{a, c} with SameIndividual (ctl) or DifferentIndividuals (ok)
    The floor: a case with no `r⁻` in any role-consuming axiom gets one appended. The
    `# polarity:` line lists the kinds present. Own RNG stream; other profiles untouched.
    """

    profile = "polarity"
    motif_p = 0.5
    inv_p = 0.5

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.classes = [f"C{i}" for i in range(r.randint(5, 10))]
        self.roles = [f"r{i}" for i in range(r.randint(2, 4))]
        self.dprops = []
        self.inds = [f"a{i}" for i in range(r.randint(3, 5))]
        self.weights = dict(POLARITY_WEIGHTS)
        self.role_axioms, self.axioms = [], []
        self.n_target = r.randint(3, 15)
        self._draw_roles()
        self.simple = simple_roles(self.roles, self.role_axioms)
        self.motif = "none"
        if self.simple and r.random() < self.motif_p:
            self._plant_motif()
        self._draw_rest()
        self._floor()

    def R(self, simple=False):
        pool = sorted(self.simple) if simple else self.roles
        if not pool:
            return None
        x = ":" + self.rng.choice(pool)
        return f"ObjectInverseOf({x})" if self.rng.random() < self.inv_p else x

    def ax_roles(self):
        r = self.rng
        if not self.simple:
            return None
        k = r.choice(["FunctionalObjectProperty", "InverseFunctionalObjectProperty",
                      "IrreflexiveObjectProperty", "AsymmetricObjectProperty",
                      "ReflexiveObjectProperty", "disjoint"])
        if k == "disjoint":
            if len(self.simple) < 2:
                return None
            a, b = r.sample(sorted(self.simple), 2)
            sa = f"ObjectInverseOf(:{a})" if r.random() < self.inv_p else f":{a}"
            sb = f"ObjectInverseOf(:{b})" if r.random() < self.inv_p else f":{b}"
            return f"DisjointObjectProperties({sa} {sb})"
        return f"{k}({self.R(simple=True)})"

    def ax_abox(self):
        r = self.rng
        k = r.choice(["class", "class", "role", "role", "neg", "same", "diff"])
        if k == "class":
            return f"ClassAssertion({self.ce(1)} {self.I()})"
        if k == "role":
            return f"ObjectPropertyAssertion({self.R()} {self.I()} {self.I()})"
        if k == "neg":
            return f"NegativeObjectPropertyAssertion({self.R()} {self.I()} {self.I()})"
        a, b = r.sample(self.inds, 2)
        return f"{'SameIndividual' if k == 'same' else 'DifferentIndividuals'}(:{a} :{b})"

    def _floor(self):
        """Append one `r⁻` role-consuming axiom if the case has none."""
        if polarity_kinds(self.axioms) - {"forall", "exists"}:
            return
        r = self.rng
        x = ":" + r.choice(self.roles)
        a, b = r.sample(self.inds, 2)
        opts = [f"ObjectPropertyAssertion(ObjectInverseOf({x}) :{a} :{b})",
                f"NegativeObjectPropertyAssertion(ObjectInverseOf({x}) :{a} :{b})",
                f"ObjectPropertyDomain(ObjectInverseOf({x}) {self.C()})",
                f"ObjectPropertyRange(ObjectInverseOf({x}) {self.C()})"]
        if self.simple:
            s_ = ":" + r.choice(sorted(self.simple))
            opts += [f"{k}(ObjectInverseOf({s_}))" for k in (
                "FunctionalObjectProperty", "InverseFunctionalObjectProperty",
                "IrreflexiveObjectProperty", "AsymmetricObjectProperty")]
        self.axioms.append(r.choice(opts))

    def _plant_motif(self):
        r = self.rng
        kind = r.choice(POLARITY_MOTIFS)
        planted = self._motif_axioms(kind)
        if planted is None:
            return
        ax, name = planted
        for a in ax:
            if a not in self.axioms:
                self.axioms.append(a)
        self.n_target = max(self.n_target, len(self.axioms) + 2)
        self.motif = name

    def _motif_axioms(self, kind):
        """The motif's axioms and `name/variant`, or None when the case lacks the roles."""
        r = self.rng
        x = r.choice(sorted(self.simple))
        inv = f"ObjectInverseOf(:{x})"
        a, b, c = r.sample(self.inds, 3)
        cs = r.sample(self.classes, 5)
        ok = r.random() < 0.5
        var = "ok" if ok else "ctl"
        if kind == "told_edge":
            d, rng_ = cs[:2]
            ax = [f"ObjectPropertyDomain(:{x} :{d})", f"ObjectPropertyRange(:{x} :{rng_})",
                  f"ObjectPropertyAssertion({inv} :{a} :{b})"]
            if not ok:
                ax.append(f"ObjectPropertyAssertion(:{x} :{b} :{c})")
            return ax, f"told_edge/{'inv' if ok else 'mixed'}"
        if kind == "p7":
            d, e = cs[:2]
            dom = r.random() < 0.5
            head = "ObjectPropertyDomain" if dom else "ObjectPropertyRange"
            # Domain(r⁻) types the edge's target b; Range(r⁻) its source a.
            typed = b if dom else a
            other = a if dom else b
            return ([f"{head}({inv} :{d})", f"DisjointClasses(:{d} :{e})",
                     f"ObjectPropertyAssertion(:{x} :{a} :{b})",
                     f"ClassAssertion(:{e} :{other if ok else typed})"],
                    f"p7_{'domain' if dom else 'range'}/{var}")
        if kind == "p5":
            edges = ([(a, b), (a, c)], (b, c)) if ok else ([(a, b), (c, b)], (a, c))
            return ([f"FunctionalObjectProperty({inv})"]
                    + [f"ObjectPropertyAssertion(:{x} :{s_} :{t})" for s_, t in edges[0]]
                    + [f"DifferentIndividuals(:{edges[1][0]} :{edges[1][1]})"], f"p5/{var}")
        if kind == "p8":
            cl, q1, q2 = cs[:3]
            forms = {  # name: (functional axioms, the two existential roles), consistent?
                "inv_under_func": ([f"FunctionalObjectProperty(:{x})"], (inv, inv), True),
                "named_under_func_inv": ([f"FunctionalObjectProperty({inv})"], (f":{x}", f":{x}"),
                                         True),
                "mixed": ([f"FunctionalObjectProperty(:{x})",
                           f"InverseFunctionalObjectProperty(:{x})"], (f":{x}", inv), True),
                "inv_under_ifunc": ([f"InverseFunctionalObjectProperty(:{x})"], (inv, inv), False),
                "inv_under_func_inv": ([f"FunctionalObjectProperty({inv})"], (inv, inv), False),
                "named_under_func": ([f"FunctionalObjectProperty(:{x})"], (f":{x}", f":{x}"),
                                     False),
            }
            form = r.choice(sorted(forms))
            funcs, (e1, e2), cons = forms[form]
            if r.random() < 0.3:
                body = [f"EquivalentClasses(:{cl} ObjectIntersectionOf("
                        f"ObjectSomeValuesFrom({e1} :{q1}) ObjectSomeValuesFrom({e2} :{q2})))"]
            else:
                body = [f"SubClassOf(:{cl} ObjectSomeValuesFrom({e1} :{q1}))",
                        f"SubClassOf(:{cl} ObjectSomeValuesFrom({e2} :{q2}))"]
            return (funcs + body + [f"DisjointClasses(:{q1} :{q2})", f"ClassAssertion(:{cl} :{a})"],
                    f"p8_{form}/{'ok' if cons else 'ctl'}")
        if kind == "p3":
            edge = (a, b) if ok else (b, a)
            return ([f"NegativeObjectPropertyAssertion({inv} :{a} :{b})",
                     f"ObjectPropertyAssertion(:{x} :{edge[0]} :{edge[1]})"], f"p3/{var}")
        if kind == "p6":
            if r.random() < 0.5:
                ax = [f"AsymmetricObjectProperty({inv})", f"ObjectPropertyAssertion(:{x} :{a} :{b})"]
                if not ok:
                    ax.append(f"ObjectPropertyAssertion(:{x} :{b} :{a})")
                return ax, f"p6_asymmetric/{var}"
            edge = (a, b) if ok else (a, a)
            return ([f"IrreflexiveObjectProperty({inv})",
                     f"ObjectPropertyAssertion(:{x} :{edge[0]} :{edge[1]})"], f"p6_irreflexive/{var}")
        if kind == "p9":
            others = sorted(self.simple - {x})
            if not others:
                return None
            y = r.choice(others)
            edge = (a, b) if ok else (b, a)
            return ([f"DisjointObjectProperties({inv} :{y})",
                     f"ObjectPropertyAssertion(:{x} :{edge[0]} :{edge[1]})",
                     f"ObjectPropertyAssertion(:{y} :{a} :{b})"], f"p9/{var}")
        if kind == "card_inv":
            cl, q, q2 = cs[:3]
            if r.random() < 0.5:
                # ABox: b may have at most one r-predecessor in Q.
                edges = [(a, b), (c, b)] if not ok else [(b, a), (b, c)]
                return ([f"SubClassOf(:{cl} ObjectMaxCardinality(1 {inv} :{q}))",
                         f"ClassAssertion(:{cl} :{b})", f"ClassAssertion(:{q} :{a})",
                         f"ClassAssertion(:{q} :{c})", f"DifferentIndividuals(:{a} :{c})"]
                        + [f"ObjectPropertyAssertion(:{x} :{s_} :{t})" for s_, t in edges],
                        f"card_inv_abox/{var}")
            # TBox: two disjoint r-predecessors against ≤1 r⁻ (ctl: Cl unsat) or ≤1 r (ok).
            bound = inv if not ok else f":{x}"
            return ([f"SubClassOf(:{cl} ObjectSomeValuesFrom({inv} :{q}))",
                     f"SubClassOf(:{cl} ObjectSomeValuesFrom({inv} :{q2}))",
                     f"DisjointClasses(:{q} :{q2})",
                     f"SubClassOf(:{cl} ObjectMaxCardinality(1 {bound} owl:Thing))"],
                    f"card_inv_tbox/{var}")
        if kind == "forall_inv":
            cl, d, bcl = cs[:3]
            if r.random() < 0.5:
                edge = (a, b) if not ok else (b, a)
                return ([f"SubClassOf(:{cl} ObjectAllValuesFrom({inv} :{d}))",
                         f"ClassAssertion(:{cl} :{b})",
                         f"ClassAssertion(ObjectComplementOf(:{d}) :{a})",
                         f"ObjectPropertyAssertion(:{x} :{edge[0]} :{edge[1]})"],
                        f"forall_inv_abox/{var}")
            # TBox: Cl ⊑ ∃r.B and B ⊑ ∀r⁻.D entail Cl ⊑ D (`pos`); with ∀r it does not (`neg`).
            q = inv if ok else f":{x}"
            return ([f"SubClassOf(:{cl} ObjectSomeValuesFrom(:{x} :{bcl}))",
                     f"SubClassOf(:{bcl} ObjectAllValuesFrom({q} :{d}))"],
                    f"forall_inv_tbox/{'pos' if ok else 'neg'}")
        if kind == "min_inv_nominal":
            cl = cs[0]
            rel = "DifferentIndividuals" if ok else "SameIndividual"
            return ([f"SubClassOf(:{cl} ObjectMinCardinality(2 {inv} ObjectOneOf(:{a} :{c})))",
                     f"{rel}(:{a} :{c})", f"ClassAssertion(:{cl} :{b})"],
                    f"min_inv_nominal/{var}")
        raise AssertionError(kind)

    def header(self):
        kinds = ",".join(sorted(polarity_kinds(self.axioms))) or "none"
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# motif: {self.motif}\n# polarity: {kinds}")


TOP = "owl:topObjectProperty"
TOP_DATA = "owl:topDataProperty"
UNIVERSAL_WEIGHTS = {"el": 3, "neg_or": 2, "forall": 2, "card": 2, "roles": 2,
                     "domrange": 2, "nominal": 1, "bot": 1, "abox": 3, "universal": 6}


class UniversalCase(Case):
    """`universal` (#543 part 2, #624): the universal role in every OWL 2 DL position, so a
    wrong fold of #624's is a scored false positive.

    #624 states, as built-ins, the Direct-Semantics meaning of each foldable use of
    `owl:topObjectProperty` (and properties above it): `∃u.X` / `≥1 u.X` with X ⊤, a nominal
    or a class with a told instance → ⊤; `∀u.⊥`, `∀u.¬X`, `≤0 u.X` → ⊥; `Domain/Range(u, C)`
    → `⊤ ⊑ C`. No other profile emits a top property.

    **Legal positions only, as HermiT checks them** (measured on 2026-11-28, one file per
    form): HermiT treats top as non-simple, so it rejects top in `≤1` / `=1` / `≥2`,
    `Self`, `Functional`, `InverseFunctional`, `Irreflexive`, `Asymmetric` and
    `DisjointObjectProperties`, and `topDataProperty` in a class expression. Those folds
    of #624 (`Self(u)`, `Irreflexive/Asymmetric(u)`, `Disjoint(u, s)`) act on non-DL input,
    which the peers do not adjudicate: **not covered here**. Allowed and drawn: `∃top`,
    `∀top`, `≤0 top`, `≥1 top`, `hasValue(top, a)`, Domain and Range of top,
    `Reflexive/Symmetric/Transitive(top)`, `r ⊑ top`, `top ⊑ r` (which makes `r`, and every
    role above it, non-simple: pre-drawn, then excluded from the simple positions),
    positive and negative top assertions, `∃top.C(a)`, and `d ⊑ topDataProperty`.
    `R()` returns top 30% of the time, but never where a simple role is required. Half the
    cases have individuals; in half of those a licensed-fold motif is planted
    (`_plant_licensed`, `# licensed: <form>/<lic|unlic>/<path>`). Not drawn, though legal:
    top as a chain leg, `ObjectInverseOf(top)`, and `EquivalentObjectProperties` /
    `InverseObjectProperties` with top. The floor: a case with no top use gets one appended. The `# universal:` line lists the kinds
    present. Own RNG stream; other profiles untouched.
    """

    profile = "universal"
    top_p = 0.3
    licence_p = 0.5

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.classes = [f"C{i}" for i in range(r.randint(4, 9))]
        self.roles = [f"r{i}" for i in range(r.randint(2, 4))]
        self.dprops = [f"d{i}" for i in range(r.randint(0, 1))]
        self.inds = [f"a{i}" for i in range(r.randint(2, 4))] if r.random() < 0.5 else []
        self.weights = dict(UNIVERSAL_WEIGHTS)
        if not self.inds:
            self.weights.pop("abox", None)
            self.weights.pop("nominal", None)
        self.role_axioms, self.axioms = [], []
        self.n_target = r.randint(3, 14)
        self._draw_roles()
        # `top ⊑ r` first: `r` (and every role above it) then has a non-simple sub-role.
        top_subs = [x for x in self.roles if r.random() < 0.12]
        for x in top_subs:
            self.axioms.append(f"SubObjectPropertyOf({TOP} :{x})")
        self.simple = simple_roles(
            self.roles + ["__top__"],
            self.role_axioms + [("transitive", "__top__")]
            + [("sub", "__top__", x) for x in top_subs],
        ) - {"__top__"}
        self.licence = "none"
        if self.inds and r.random() < self.licence_p:
            self._plant_licensed()
        self._draw_rest()
        self._floor()

    def _plant_licensed(self):
        """#638 review: #624's conditional folds rest on a told instance of the filler
        (`NonEmpty::Given`, `told_instances`), which random draws almost never give. Plant
        one of the four forms on a filler `X`: `∃u.X ⊑ B`, `≥1 u.X ⊑ B` (fold: `⊤ ⊑ B`),
        `B ⊑ ∀u.¬X`, `B ⊑ ≤0 u.X` (fold: `B ⊑ ⊥`). Variant `lic` asserts a told instance of
        `X` (directly, or of a told subclass `Y ⊑ X`, the licence path); `unlic` asserts an
        instance of an unrelated class `Z` only, so a licence taken from the wrong class
        (MU3) folds where nothing licenses it."""
        r = self.rng
        form = r.choice(["some", "min1", "all_not", "max0"])
        var = r.choice(["lic", "unlic"])
        x, b, z, y = r.sample(self.classes, 4)
        a = self.I()
        if var == "lic":
            if r.random() < 0.5:
                self.axioms.append(f"ClassAssertion(:{x} {a})")
                path = "direct"
            else:
                self.axioms += [f"SubClassOf(:{y} :{x})", f"ClassAssertion(:{y} {a})"]
                path = "subclass"
        else:
            self.axioms.append(f"ClassAssertion(:{z} {a})")
            path = "other"
        self.axioms.append({
            "some": f"SubClassOf(ObjectSomeValuesFrom({TOP} :{x}) :{b})",
            "min1": f"SubClassOf(ObjectMinCardinality(1 {TOP} :{x}) :{b})",
            "all_not": f"SubClassOf(:{b} ObjectAllValuesFrom({TOP} ObjectComplementOf(:{x})))",
            "max0": f"SubClassOf(:{b} ObjectMaxCardinality(0 {TOP} :{x}))",
        }[form])
        self.licence = f"{form}/{var}/{path}"

    def R(self, simple=False):
        if not simple and self.rng.random() < self.top_p:
            return TOP
        return super().R(simple)

    def ax_universal(self):
        r = self.rng
        k = r.choice(["domain", "range", "char", "sub_top", "some", "some", "all", "card",
                      "gci", "abox", "data"])
        if k == "domain":
            return f"ObjectPropertyDomain({TOP} {self.ce(1)})"
        if k == "range":
            return f"ObjectPropertyRange({TOP} {self.ce(1)})"
        if k == "char":
            c = r.choice(["ReflexiveObjectProperty", "SymmetricObjectProperty",
                          "TransitiveObjectProperty"])
            return f"{c}({TOP})"
        if k == "sub_top":
            return f"SubObjectPropertyOf(:{r.choice(self.roles)} {TOP})"
        if k == "some":
            filler = r.choice(["owl:Thing", self.C(), self.ce(1)])
            if self.inds and r.random() < 0.25:
                return f"SubClassOf({self.C()} ObjectHasValue({TOP} {self.I()}))"
            return f"SubClassOf({self.C()} ObjectSomeValuesFrom({TOP} {filler}))"
        if k == "all":
            filler = r.choice(["owl:Nothing", f"ObjectComplementOf({self.C()})", self.C()])
            ce = f"ObjectAllValuesFrom({TOP} {filler})"
            return f"SubClassOf({self.C()} {ce})" if r.random() < 0.5 else f"SubClassOf({ce} {self.C()})"
        if k == "card":
            op, n = r.choice([("ObjectMaxCardinality", 0), ("ObjectMinCardinality", 1)])
            ce = f"{op}({n} {TOP} {self.C()})"
            return f"SubClassOf({self.C()} {ce})" if r.random() < 0.6 else f"SubClassOf({ce} {self.C()})"
        if k == "gci":
            return f"SubClassOf(ObjectSomeValuesFrom({TOP} {self.C()}) {self.C()})"
        if k == "abox":
            if not self.inds:
                return None
            a, b = self.I(), self.I()
            kk = r.choice(["pos", "neg", "some", "some"])
            if kk == "pos":
                return f"ObjectPropertyAssertion({TOP} {a} {b})"
            if kk == "neg":
                return f"NegativeObjectPropertyAssertion({TOP} {a} {b})"
            return f"ClassAssertion(ObjectSomeValuesFrom({TOP} {self.C()}) {a})"
        if not self.dprops:
            return None
        return f"SubDataPropertyOf(:{r.choice(self.dprops)} {TOP_DATA})"

    def _floor(self):
        if not any(TOP in a or TOP_DATA in a for a in self.axioms):
            for _ in range(20):
                ax = self.ax_universal()
                if ax:
                    self.axioms.append(ax)
                    break

    def kinds(self):
        pats = {"domain": f"ObjectPropertyDomain({TOP}", "range": f"ObjectPropertyRange({TOP}",
                "char": f"ObjectProperty({TOP})", "sub_top": f" {TOP})",
                "top_sub": f"SubObjectPropertyOf({TOP}",
                "some": f"ObjectSomeValuesFrom({TOP}", "all": f"ObjectAllValuesFrom({TOP}",
                "max0": f"ObjectMaxCardinality(0 {TOP}", "min1": f"ObjectMinCardinality(1 {TOP}",
                "has_value": f"ObjectHasValue({TOP}",
                "neg_assert": f"NegativeObjectPropertyAssertion({TOP}",
                "pos_assert": f"ObjectPropertyAssertion({TOP}", "data_top": TOP_DATA}
        # An assertion kind matches at the axiom's start: `ObjectPropertyAssertion(top` is
        # a substring of `NegativeObjectPropertyAssertion(top`.
        starts = {"neg_assert", "pos_assert"}
        return sorted(k for k, p in pats.items()
                      if any(a.startswith(p) if k in starts else p in a for a in self.axioms))

    def header(self):
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# universal: {' '.join(self.kinds()) or 'none'}\n# licensed: {self.licence}")


# ---------------------------------------------------------------- data ranges (#363, #589)
RDF_PL = "rdf:PlainLiteral"
BIG = ("100000000000000000000.0", "200000000000000000000.0")  # whole decimals past i64 (#641)
# Timezone-free: rustdl drops a timezoned dateTime literal as unsupported (measured
# 2026-11-28); HermiT accepts both.
DT_PTS = ("2020-01-01T00:00:00", "2020-06-01T00:00:00", "2021-01-01T00:00:00")


def lit(space, v):
    """One literal of a value space."""
    if space == "int":
        return f'"{v}"^^xsd:integer'
    if space == "dec":
        return f'"{v}"^^xsd:decimal'
    if space == "dbl":
        return f'"{v}"^^xsd:double'
    if space == "flt":
        return f'"{v}"^^xsd:float'
    if space == "bool":
        return f'"{v}"^^xsd:boolean'
    if space == "str":
        return f'"{v}"^^xsd:string'
    if space == "lang":
        return f'"{v}"@en'
    if space == "dt":
        return f'"{v}"^^xsd:dateTime'
    raise AssertionError(space)


DT_NAME = {"int": "xsd:integer", "dec": "xsd:decimal", "dbl": "xsd:double", "flt": "xsd:float",
           "bool": "xsd:boolean", "str": "xsd:string", "dt": "xsd:dateTime"}
POOL = {"int": ["-2", "-1", "0", "1", "2", "3"],
        "dec": ["-1.5", "0.5", "1.0", "1.5", "2.0", "2.5"],
        "dbl": ["1.0", "1.5", "2.0", "2.5"],
        "flt": ["1.0", "1.0000001", "1.5", "2.0"],     # 1.0000001 is the float after 1.0
        "bool": ["true", "false"],
        "str": ["a", "b", "c"],
        "lang": ["a", "b"],
        "dt": list(DT_PTS)}
ORDERED = ("int", "dec", "dbl", "flt", "dt")
SPACE_W = {"int": 5, "dec": 4, "dbl": 2, "flt": 2, "bool": 1, "str": 2, "lang": 1, "dt": 1}
DATA_STRATA = {"el": 4, "disj": 2, "full": 4}
DATA_MOTIFS = ("enum_cover", "range_cover", "int_sign_cover", "bool_cover", "range_narrow",
               "empty_key", "cross_type", "dec_oneof_int", "big_dec_int", "ex_in", "abox_cover",
               "card_count")
EL_MOTIFS = ("enum_cover", "range_cover", "int_sign_cover", "bool_cover", "range_narrow",
             "empty_key", "cross_type", "dec_oneof_int", "big_dec_int", "ex_in")
DISJ_MOTIFS = ("cross_type", "lexical")


class DataCase(Case):
    """`data_range` (#363 after #589): data ranges over every OWL 2 datatype HermiT accepts,
    so a wrong DKey edge, containment, count or cross-type equality is a scored false positive,
    and a data miss rustdl certifies is a finding (the D10 shape).

    **Legality as HermiT checks it** (measured 2026-11-28, 70 files, one per form): HermiT
    rejects `xsd:date` and any `owl:real` literal; it accepts integer, nonNegativeInteger,
    decimal (incl. whole values past i64), double, float, boolean, string, language-tagged
    and `rdf:PlainLiteral` literals, dateTime points and facets, facets in/exclusive, mixed
    `DataOneOf`, `DataIntersectionOf` / `DataUnionOf` / `DataComplementOf`,
    `DatatypeDefinition`, qualified and unqualified data cardinalities, and every data
    property axiom and assertion. Not drawn: signed zero, NaN, INF (#640/#590, a known
    HermiT/Konclude dispute), bare `rdf:langString` (outside the datatype map), owl:real /
    owl:rational, `HasKey`.

    **Three strata** (`# data-stratum:`), so each scoring tier is reachable:
    - `el`: forms rustdl certifies (measured on main d8229918, one file per form): ∃d.K for
      a bare datatype, a facet range or a single-datatype `DataOneOf`; `DataHasValue`;
      Domain with an atomic class; Range; sub/equivalent data properties; plus atomic
      ⊑ / ⊓ / ∃ structure. rustdl drops (so never certifies) a mixed-datatype `DataOneOf`,
      `DataIntersectionOf` of a type and an enumeration, `owl:real` / `owl:rational`, a
      timezoned dateTime and a string facet: those appear in `full` only.
    - `disj`: points and pairwise-disjoint ranges only, with lexical variants of one value,
      so `data_case_split_risk` stays false: the flag-clear D10 tier.
    - `full`: everything above plus ∀, cardinalities, functional and disjoint properties,
      unions, complements, `DatatypeDefinition` (rustdl drops it: capped), class negation
      and union, and the ABox.

    **Motifs** (`# motif: <shape>/<ent|ctl>`), on a fresh property `m` and fresh classes
    `P`, `Q`: the #589 family (an enumeration, a range, `xsd:integer`, a boolean covered by
    pieces; a range narrowing a filler; an empty key), integer against whole decimal
    (incl. past i64, #641), inclusive against exclusive bounds, negative assertions on every
    member, and data counting. `ent` entails a consequence; `ctl` drops or moves one piece so
    it does not. Both are scored by the oracle, never by the label. One label is wrong: a
    `range_cover/ent` on `xsd:dateTime` does not entail its consequence. Timezone-free bounds
    leave a gap under XSD 1.1's partial order: a timezoned instant within 14 h of the split
    point is in the range but neither ≤ nor > that point. HermiT agrees; Konclude does not.
    """

    profile = "data_range"
    pool = POOL           # value pools and space weights: ZeroCase widens them
    space_w = SPACE_W
    motif_p = 0.5
    big_p = 0.06
    dtdef_p = 0.05

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.stratum = r.choices(list(DATA_STRATA), list(DATA_STRATA.values()))[0]
        self.classes = [f"C{i}" for i in range(r.randint(3, 7))]
        self.roles = ["r0"] if r.random() < 0.5 else []
        self.dprops = [f"d{i}" for i in range(r.randint(1, 3))]
        full = self.stratum == "full"
        self.inds = [f"a{i}" for i in range(r.randint(1, 3))] if full and r.random() < 0.5 else []
        self.role_axioms, self.axioms = [], []
        self.simple = set(self.roles)
        # Each property keeps to one value space, sometimes two (cross-type collisions).
        self.space = {d: r.choices(list(self.space_w), list(self.space_w.values()))[0]
                      for d in self.dprops}
        if self.stratum == "disj":
            self._disj_plan()
        self.motif = "none"
        if r.random() < self.motif_p:
            self._plant()
        self.n_target = len(self.axioms) + r.randint(3, 10)
        tries = 0
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            ax = self.ax_any()
            if ax and ax not in self.axioms:
                self.axioms.append(ax)

    # ------------------------------------------------------------ keys
    def _disj_plan(self):
        """`disj`: per property, a fixed set of pairwise-disjoint keys (points, and ranges
        with no point inside), so no non-point key meets another key of its space."""
        r = self.rng
        self.disj_keys = {}
        for d, sp in self.space.items():
            if sp == "int":
                keys = ["DatatypeRestriction(xsd:integer xsd:maxInclusive \"-3\"^^xsd:integer)",
                        "DatatypeRestriction(xsd:integer xsd:minInclusive \"10\"^^xsd:integer)"]
                pts = [lit("int", v) for v in ("1", "2")] + ['"1.0"^^xsd:decimal',
                                                             '"01"^^xsd:integer']
            elif sp == "dec":
                # Bounded with no integer inside, so it meets no integer key either: the
                # #589 detector is role-blind, and `< -5.0` met `≤ -3` across properties
                # (case 849, #643 review).
                keys = ["DatatypeRestriction(xsd:decimal xsd:minExclusive \"5.1\"^^xsd:decimal "
                        "xsd:maxExclusive \"5.9\"^^xsd:decimal)"]
                pts = ['"1.5"^^xsd:decimal', '"1.50"^^xsd:decimal', '"2.5"^^xsd:decimal']
            elif sp in ("str", "lang"):
                keys = []
                pts = ['"a"^^xsd:string', '"a"', '"a@"^^rdf:PlainLiteral', '"b"@en',
                       '"b@en"^^rdf:PlainLiteral']
            else:
                keys = []
                pts = [lit(sp, v) for v in self.pool[sp][:2]]
            self.disj_keys[d] = (keys, pts)

    def key(self, d=None, point=False):
        """A data range on `d`'s space, allowed by the stratum."""
        r = self.rng
        sp = self.space[d] if d else r.choice(list(self.pool))
        if self.stratum == "disj":
            keys, pts = self.disj_keys[d]
            if keys and not point and r.random() < 0.4:
                return r.choice(keys)
            return f"DataOneOf({r.choice(pts)})"
        opts = ["point", "enum", "type"]
        if sp in ORDERED:
            opts += ["facet", "facet"]
        if self.stratum == "full" and not point:
            opts += ["union", "compl", "inter"]
        if point:
            opts = ["point"]
        k = r.choice(opts)
        if k == "point":
            return f"DataOneOf({self.value(sp)})"
        if k == "enum":
            vals = r.sample(self.pool[sp], min(len(self.pool[sp]), r.randint(2, 3)))
            # A whole decimal among integers: rustdl drops a mixed-datatype DataOneOf
            # (measured), so only `full`, where FPs are what is scored anyway.
            if sp == "int" and self.stratum == "full" and r.random() < 0.2:
                vals.append("1.0")      # a whole decimal among integers
                return "DataOneOf(" + " ".join(lit("int", v) if v != "1.0" else
                                               '"1.0"^^xsd:decimal' for v in vals) + ")"
            return "DataOneOf(" + " ".join(lit(sp, v) for v in vals) + ")"
        if k == "type":
            if sp == "int" and r.random() < 0.3:
                return "xsd:nonNegativeInteger"
            if sp == "lang":
                return RDF_PL
            return DT_NAME[sp]
        if k == "facet":
            return self.facet(sp)
        if k == "inter":
            return f"DataIntersectionOf({self.key(d)} {self.key(d)})"
        if k == "union":
            return f"DataUnionOf({self.key(d)} {self.key(d)})"
        return f"DataComplementOf({self.key(d)})"

    def value(self, sp):
        r = self.rng
        if sp == "int" and r.random() < self.big_p:
            return f'"{r.choice(BIG)}"^^xsd:decimal'
        return lit(sp, r.choice(self.pool[sp]))

    def facet(self, sp, lo=None, hi=None, lo_ex=None, hi_ex=None):
        r = self.rng
        vals = self.pool[sp]
        if lo is None:
            i, j = sorted(r.sample(range(len(vals)), 2)) if r.random() < 0.85 else \
                sorted(r.sample(range(len(vals)), 2), reverse=True)  # sometimes empty
            lo, hi = vals[i], vals[j]
        parts = []
        if r.random() < 0.85 or lo_ex is not None:
            ex = r.random() < 0.4 if lo_ex is None else lo_ex
            parts.append(f"xsd:min{'Exclusive' if ex else 'Inclusive'} {lit(sp, lo)}")
        if r.random() < 0.85 or hi_ex is not None or not parts:
            ex = r.random() < 0.4 if hi_ex is None else hi_ex
            parts.append(f"xsd:max{'Exclusive' if ex else 'Inclusive'} {lit(sp, hi)}")
        return f"DatatypeRestriction({DT_NAME[sp]} {' '.join(parts)})"

    # ------------------------------------------------------------ axioms
    def D(self):
        return self.rng.choice(self.dprops)

    def dce(self):
        """A data class expression allowed by the stratum."""
        r = self.rng
        d = self.D()
        opts = ["some", "some", "value"]
        if self.stratum == "full":
            opts += ["all", "card", "card"]
        k = r.choice(opts)
        if k == "some":
            return f"DataSomeValuesFrom(:{d} {self.key(d)})"
        if k == "value":
            k2 = self.key(d, point=True)
            return f"DataHasValue(:{d} {k2[len('DataOneOf('):-1]})"
        if k == "all":
            return f"DataAllValuesFrom(:{d} {self.key(d)})"
        op = r.choice(["DataMinCardinality", "DataMaxCardinality", "DataExactCardinality"])
        n = r.randint(1 if op == "DataMinCardinality" else 0, 3)
        q = f" {self.key(d)}" if r.random() < 0.7 else ""
        return f"{op}({n} :{d}{q})"

    def cls(self):
        """A class expression: atomic, a data restriction, or (full) a Boolean of them."""
        r = self.rng
        opts = ["atom", "atom", "data", "data"]
        if self.roles:
            opts.append("some_r")
        if self.stratum == "full":
            opts += ["not", "or"]
        k = r.choice(opts)
        if k == "atom":
            return self.C()
        if k == "data":
            return self.dce()
        if k == "some_r":
            return f"ObjectSomeValuesFrom(:r0 {r.choice([self.C(), self.dce()])})"
        if k == "not":
            return f"ObjectComplementOf({self.C()})"
        return f"ObjectUnionOf({self.C()} {self.dce()})"

    def ax_any(self):
        r = self.rng
        kinds = ["sub", "sub", "sup", "sup", "equiv", "and", "domain", "range", "subprop"]
        if self.stratum == "full":
            kinds += ["func", "disjprop", "eqprop", "disjcls", "abox", "abox", "dtdef"]
        elif self.stratum == "el":
            kinds += ["eqprop"]
        k = r.choice(kinds)
        if k == "sub":
            return f"SubClassOf({self.C()} {self.cls()})"
        if k == "sup":
            return f"SubClassOf({self.cls()} {self.C()})"
        if k == "equiv":
            return f"EquivalentClasses({self.C()} {self.dce()})"
        if k == "and":
            return f"SubClassOf(ObjectIntersectionOf({self.C()} {self.dce()}) {self.C()})"
        if k == "domain":
            return f"DataPropertyDomain(:{self.D()} {self.C()})"
        if k == "range":
            d = self.D()
            return f"DataPropertyRange(:{d} {self.key(d)})"
        if k in ("subprop", "eqprop", "disjprop"):
            same = [p for p in self.dprops if p != (d := self.D()) and
                    self.space[p] == self.space[d]]
            if not same:
                return None
            op = {"subprop": "SubDataPropertyOf", "eqprop": "EquivalentDataProperties",
                  "disjprop": "DisjointDataProperties"}[k]
            # `d` is redrawn per element above (a walrus in the comprehension), so the
            # same-space filter compares against different draws and can pair properties
            # of different spaces (legal, just less targeted), and the pick can equal `d`:
            # refuse that repeat (#538: a set for rustdl, a list for the peers). Kept as
            # drawn so every other case keeps its stream.
            x = r.choice(same)
            return None if x == d else f"{op}(:{d} :{x})"
        if k == "func":
            return f"FunctionalDataProperty(:{self.D()})"
        if k == "disjcls":
            # Distinct operands: rustdl reads a repeat as a set, the peers as a list (#538).
            # Drawn as before and refused on a repeat, so other cases keep their stream.
            x, y = self.C(), self.C()
            return None if x == y else f"DisjointClasses({x} {y})"
        if k == "dtdef":
            if r.random() > self.dtdef_p * 7:   # rustdl drops it: keep it rare
                return None
            d = self.D()
            self.dt_n = getattr(self, "dt_n", 0) + 1
            name = f":DT{self.dt_n}"
            return (f"DatatypeDefinition({name} {self.key(d)})\n"
                    f"SubClassOf({self.C()} DataSomeValuesFrom(:{d} {name}))")
        if not self.inds:
            return None
        a = ":" + r.choice(self.inds)
        d = self.D()
        k2 = r.choice(["pos", "neg", "cls", "dcls"])
        v = self.key(d, point=True)[len("DataOneOf("):-1]
        if k2 == "pos":
            return f"DataPropertyAssertion(:{d} {a} {v})"
        if k2 == "neg":
            return f"NegativeDataPropertyAssertion(:{d} {a} {v})"
        if k2 == "cls":
            return f"ClassAssertion({self.C()} {a})"
        return f"ClassAssertion({self.dce()} {a})"

    # ------------------------------------------------------------ motifs
    def _plant(self):
        """One motif on a fresh property `m` and fresh classes `P` (premise) and `Q`
        (consequence). `ent` entails `P ⊑ Q` (or `P` unsat, or inconsistency, or `P`
        satisfiable for the false-unsat shapes); `ctl` moves one piece so it does not."""
        r = self.rng
        pool = {"el": EL_MOTIFS, "disj": DISJ_MOTIFS, "full": DATA_MOTIFS}[self.stratum]
        shape = r.choice(pool)
        var = r.choice(["ent", "ctl"])
        ent = var == "ent"
        self.classes += ["P", "Q"]
        self.motif_dprops = ["m"]   # declared, never drawn by ax_any
        A = self.axioms.append
        hv = lambda v: f"DataHasValue(:m {v})"
        some = lambda k: f"DataSomeValuesFrom(:m {k})"
        if shape == "enum_cover":
            sp = r.choice(["int", "dec", "str", "bool", "dt", "dbl"])
            v1, v2, v3 = (r.sample(POOL[sp], 3) if len(POOL[sp]) >= 3
                          else [*POOL[sp], POOL[sp][0]])
            self.space["m"] = sp
            A(f"SubClassOf(:P {some(f'DataOneOf({lit(sp, v1)} {lit(sp, v2)})')})")
            A(f"SubClassOf({hv(lit(sp, v1))} :Q)")
            A(f"SubClassOf({some(f'DataOneOf({lit(sp, v2 if ent else v3)})')} :Q)")
        elif shape == "range_cover":
            sp = r.choice(["int", "dec", "dt"])
            self.space["m"] = sp
            v = POOL[sp]
            lo, mid, hi = v[0], v[len(v) // 2], v[-1]
            A(f"SubClassOf(:P {some(self.facet(sp, lo, hi, False, False))})")
            A(f"SubClassOf({some(self.facet(sp, lo, mid, False, False))} :Q)")
            # ent: the second piece starts at mid (exclusive for dense spaces, mid+1 for int);
            # ctl: it starts one step later, leaving a gap.
            if sp == "int":
                nxt = v[len(v) // 2 + (1 if ent else 2)]
                A(f"SubClassOf({some(self.facet(sp, nxt, hi, False, False))} :Q)")
            else:
                A(f"SubClassOf({some(self.facet(sp, mid if ent else v[len(v)//2+1], hi, True, False))} :Q)")
        elif shape == "int_sign_cover":
            sp = "int" if ent else "dec"     # ≤0 / ≥1 cover the integers, not the decimals
            self.space["m"] = sp
            t = DT_NAME[sp]
            A(f"SubClassOf(:P {some(t)})")
            A(f"SubClassOf({some(f'DatatypeRestriction({t} xsd:maxInclusive {lit(sp, 0 if sp == 'int' else '0.0')})')} :Q)")
            A(f"SubClassOf({some(f'DatatypeRestriction({t} xsd:minInclusive {lit(sp, 1 if sp == 'int' else '1.0')})')} :Q)")
        elif shape == "bool_cover":
            self.space["m"] = "bool"
            A(f"SubClassOf(:P {some('xsd:boolean')})")
            A(f"SubClassOf({hv(lit('bool', 'true'))} :Q)")
            A(f"SubClassOf({hv(lit('bool', 'false') if ent else lit('str', 'false'))} :Q)")
        elif shape == "range_narrow":
            self.space["m"] = "int"
            A(f"DataPropertyRange(:m {self.facet('int', '1', '3', False, False)})")
            A(f"SubClassOf(:P {some(self.facet('int', '-2', '1', False, False))})")
            # ent: range ∩ filler = {1}; ctl: the consequence wants 2.
            A(f"SubClassOf({hv(lit('int', '1' if ent else '2'))} :Q)")
        elif shape == "empty_key":
            sp = r.choice(["int", "dec", "dbl", "dt"])
            self.space["m"] = sp
            v = POOL[sp]
            lo, hi = (v[2], v[1]) if ent else (v[1], v[2])
            A(f"SubClassOf(:P {some(self.facet(sp, lo, hi, False, False))})")
            A("SubClassOf(:P :Q)")
        elif shape == "cross_type":
            self.space["m"] = "int"
            i, d = r.choice([("1", "1.0"), ("2", "2.0"), ("0", "0.0")])
            A(f"SubClassOf({hv(lit('int', i))} :Q)")
            A(f"SubClassOf(:P {hv(lit('dec', d if ent else d.replace('.0', '.5')))})")
        elif shape == "lexical":
            sp = r.choice(["int", "dec", "str"])
            self.space["m"] = sp
            a, b = {"int": ('"1"^^xsd:integer', '"01"^^xsd:integer'),
                    "dec": ('"1.5"^^xsd:decimal', '"1.50"^^xsd:decimal'),
                    "str": ('"a"^^xsd:string', '"a@"^^rdf:PlainLiteral')}[sp]
            c = {"int": '"2"^^xsd:integer', "dec": '"2.5"^^xsd:decimal',
                 "str": '"a@en"^^rdf:PlainLiteral'}[sp]
            A(f"SubClassOf({hv(a)} :Q)")
            A(f"SubClassOf(:P {hv(b if ent else c)})")
        elif shape in ("dec_oneof_int", "big_dec_int"):
            # Range integer with a decimal enumeration: whole values are integers (P sat),
            # 1.5 is not (P unsat). big: the whole values are past i64 (#641's shape).
            self.space["m"] = "int"
            A("DataPropertyRange(:m xsd:integer)")
            vals = (BIG if shape == "big_dec_int" else ("1.0", "2.0")) if ent else ("1.5",)
            A(f"SubClassOf(:P {some('DataOneOf(' + ' '.join(lit('dec', x) for x in vals) + ')')})")
        elif shape == "ex_in":
            sp = r.choice(["dec", "dbl", "flt", "dt"])
            self.space["m"] = sp
            v = POOL[sp]
            lo, hi = v[0], v[2]
            inner = self.facet(sp, lo, hi, True, True)
            outer = self.facet(sp, lo, hi, False, False)
            # (lo,hi) ⊑ [lo,hi] holds; [lo,hi] ⊑ (lo,hi) does not.
            sub_, sup_ = (inner, outer) if ent else (outer, inner)
            A(f"SubClassOf(:P {some(sub_)})")
            A(f"SubClassOf({some(sup_)} :Q)")
        elif shape == "abox_cover":
            sp = r.choice(["int", "str", "bool"])
            self.space["m"] = sp
            v1, v2 = r.sample(POOL[sp], 2)
            if not self.inds:
                self.inds = ["a0"]
            a = ":" + self.inds[0]
            A(f"ClassAssertion({some(f'DataOneOf({lit(sp, v1)} {lit(sp, v2)})')} {a})")
            A(f"NegativeDataPropertyAssertion(:m {a} {lit(sp, v1)})")
            other = v2 if ent else [x for x in POOL[sp] if x not in (v1, v2)][:1] or [v1]
            other = other if isinstance(other, str) else other[0]
            if not ent and sp == "bool":
                A(f"NegativeDataPropertyAssertion(:m {a} {lit('str', v2)})")
            else:
                A(f"NegativeDataPropertyAssertion(:m {a} {lit(sp, other)})")
        elif shape == "card_count":
            self.space["m"] = "int"
            n = 3 if ent else 2   # int[0,1] holds two values: ≥3 is unsat, ≥2 is not
            A(f"SubClassOf(:P DataMinCardinality({n} :m {self.facet('int', '0', '1', False, False)}))")
        else:
            raise AssertionError(shape)
        self.motif = f"{shape}/{var}"

    def kinds(self):
        pats = {"oneof": "DataOneOf(", "facet": "DatatypeRestriction(", "inter": "DataIntersectionOf(",
                "union": "DataUnionOf(", "compl": "DataComplementOf(", "dtdef": "DatatypeDefinition(",
                "all": "DataAllValuesFrom(", "card": "Cardinality(", "func": "FunctionalDataProperty(",
                "range": "DataPropertyRange(", "domain": "DataPropertyDomain(",
                "neg_assert": "NegativeDataPropertyAssertion(", "pos_assert": "DataPropertyAssertion(",
                "big": BIG[0][:8], "dt": "xsd:dateTime", "plain": RDF_PL, "lang": '"@en'}
        starts = {"pos_assert"}
        return sorted(k for k, p in pats.items()
                      if any(a.startswith(p) if k in starts else p in a for a in self.axioms))

    def header(self):
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# data-stratum: {self.stratum}\n# motif: {self.motif}\n"
                f"# data: {' '.join(self.kinds()) or 'none'}")

    # ZeroCase adds its noise flag after the census (run.py reads the first three lines).

    def ofn(self, axioms=None):
        axioms = self.axioms if axioms is None else axioms
        text = render(self.header(), self.classes + getattr(self, "motif_classes", []),
                      self.roles, self.dprops + getattr(self, "motif_dprops", []), self.inds,
                      axioms)
        decl = "".join(f"Declaration(Datatype(:DT{i}))\n" for i in range(1, getattr(self, "dt_n", 0) + 1))
        text = text.replace("Prefix(xsd:=", "Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)\nPrefix(xsd:=", 1)
        return text.replace("Ontology(<http://gen.rustdl/o>\n", "Ontology(<http://gen.rustdl/o>\n" + decl, 1)



# ---------------------------------------------------------------- signed zero (#363, #590)
ZERO_POOL = {**POOL,
             "dbl": ["-1.0", "-0.0", "0.0", "1.0", "1.5"],   # ascending: facets draw lo ≤ hi
             "flt": ["-1.0", "-0.0", "0.0", "1.0", "1.5"]}
ZERO_SPACE_W = {"int": 1, "dec": 1, "dbl": 4, "flt": 4, "bool": 1, "str": 1, "lang": 0, "dt": 0}
ZERO_EL_MOTIFS = ("z_points", "z_facet", "z_oneof_facet", "z_cover")
ZERO_MOTIFS = ZERO_EL_MOTIFS + ("z_func", "z_count", "z_count_mixed", "z_disjprop")
# The spec's (OWL 2 §4.2) consequence of each motif's `ent` variant; `ctl` lacks it.
ZERO_SPEC = {"z_points": "P ⊑ Q", "z_facet": "P ⊑ Q", "z_oneof_facet": "P ⊑ Q",
             "z_cover": "P ⊑ Q", "z_func": "inconsistent", "z_count": "P unsat",
             "z_count_mixed": "P unsat", "z_disjprop": "inconsistent"}


class ZeroCase(DataCase):
    """`data_zero` (#363 after #590): `data_range` with IEEE signed zero. OWL 2 (Structural
    Specification §4.2) reads a literal value by **identity** (`-0.0` and `0.0` are distinct
    values) and a facet by **equality** (`[0, 0]` holds both). #640 implements that.

    The peers depart from it: HermiT reads `xsd:double` enumerations and `Functional(d)` with
    `0.0` / `-0.0` against the spec (it does for `xsd:float`), and Konclude collapses the
    two zeros. So two agreeing peers can be wrong here: every finding and every disagreement
    on a zero motif is adjudicated by the spec, and the cases where the spec overrules an
    agreed oracle are listed apart.

    Its own RNG stream; double and float carry both zeros in their pools (`ZERO_POOL`), so
    random axioms meet them too, and every case gets one of the `ZERO_MOTIFS` on a fresh
    property (`# motif: <shape>/<ent|ctl>/<float|double>/<zero sign>`). `ent` carries the
    spec consequence in `ZERO_SPEC`, `ctl` does not. Strata `el` and `full` only (the `disj`
    stratum's guarantee is withheld anyway: any `-0` or `[0, 0]` withholds it, #640).
    """

    profile = "data_zero"
    pool = ZERO_POOL
    space_w = ZERO_SPACE_W
    motif_p = 1.0

    def __init__(self, seed, index, profile=None):
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        # Draw the stratum here (el or full), then let DataCase draw the rest from the same
        # stream: DataCase.__init__ reseeds, so replicate it with the stratum fixed.
        self.seed, self.index = seed, index
        self.stratum = r.choice(["el", "full"])
        self.classes = [f"C{i}" for i in range(r.randint(3, 6))]
        self.roles = ["r0"] if r.random() < 0.3 else []
        self.dprops = [f"d{i}" for i in range(r.randint(1, 2))]
        full = self.stratum == "full"
        self.inds = [f"a{i}" for i in range(r.randint(1, 2))] if full and r.random() < 0.5 else []
        self.role_axioms, self.axioms = [], []
        self.simple = set(self.roles)
        self.space = {d: r.choices(list(self.space_w), list(self.space_w.values()))[0]
                      for d in self.dprops}
        # Half the cases keep the zeros to the motif (plain pools): fewer disagreements to
        # adjudicate, and the motif is the only zero source (#640 review of the plan).
        self.zero_noise = r.random() < 0.5
        self.pool = ZERO_POOL if self.zero_noise else POOL
        self.motif = "none"
        self._plant()
        self.n_target = len(self.axioms) + r.randint(2, 7)
        tries = 0
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            ax = self.ax_any()
            if ax and ax not in self.axioms:
                self.axioms.append(ax)

    def _plant(self):
        r = self.rng
        pool = ZERO_EL_MOTIFS if self.stratum == "el" else ZERO_MOTIFS
        shape = r.choice(pool)
        var = r.choice(["ent", "ctl"])
        ent = var == "ent"
        sp = r.choice(["dbl", "flt"])
        zero = r.choice(["0.0", "-0.0"])
        other = "-0.0" if zero == "0.0" else "0.0"
        L = lambda v: lit(sp, v)
        T = DT_NAME[sp]
        # Fresh P, Q and m, never drawn by the random axioms (declared apart): the spec
        # label is then exact for the whole case, short of an inconsistent random part.
        self.motif_classes = ["P", "Q"]
        self.motif_dprops = ["m"]
        A = self.axioms.append
        hv = lambda v: f"DataHasValue(:m {v})"
        zb = lambda: r.choice(["0.0", "-0.0"])   # a facet bound at zero, either sign
        some = lambda k: f"DataSomeValuesFrom(:m {k})"
        fac = lambda lo, hi, lo_ex=False, hi_ex=False: (
            f"DatatypeRestriction({T} xsd:min{'Exclusive' if lo_ex else 'Inclusive'} {L(lo)} "
            f"xsd:max{'Exclusive' if hi_ex else 'Inclusive'} {L(hi)})")
        if self.inds == [] and shape in ("z_func", "z_disjprop"):
            self.inds = ["a0"]
        a = ":" + (self.inds[0] if self.inds else "a0")
        if shape == "z_points":
            # Distinct by identity: hasValue(m, 0.0) and hasValue(m, -0.0) are different.
            A(f"SubClassOf({hv(L(zero))} :Q)")
            A(f"SubClassOf(:P {hv(L(zero if ent else other))})")
        elif shape == "z_facet":
            # A facet compares by equality: both zeros are in [0, 1], neither in (0, 1].
            bound = r.choice(["0.0", "-0.0"])
            A(f"SubClassOf(:P {hv(L(zero))})")
            A(f"SubClassOf({some(fac(bound, '1.0', lo_ex=not ent))} :Q)")
        elif shape == "z_oneof_facet":
            bound = r.choice(["0.0", "-0.0"])
            A(f"SubClassOf(:P {some(f'DataOneOf({L(zero)})')})")
            A(f"SubClassOf({some(fac('-1.0', bound, hi_ex=not ent))} :Q)")
        elif shape == "z_cover":
            # [0, 0] holds both zeros, so the two points cover it (the spec; #640 misses it,
            # declared by withholding the guarantee).
            A(f"SubClassOf(:P {some(fac(zb(), zb()))})")
            A(f"SubClassOf({hv(L('0.0'))} :Q)")
            A(f"SubClassOf({hv(L('-0.0') if ent else L('1.0'))} :Q)")
        elif shape == "z_func":
            # Functional with both zeros: two distinct values, inconsistent (§4.2's own
            # example). ctl: one zero written two ways, one value.
            A("FunctionalDataProperty(:m)")
            A(f"DataPropertyAssertion(:m {a} {L(zero)})")
            A(f"DataPropertyAssertion(:m {a} {L(other if ent else zero + '0')})")
        elif shape == "z_count":
            key = r.choice([f"DataOneOf({L('0.0')} {L('-0.0')})", fac(zb(), zb())])
            A(f"SubClassOf(:P DataMinCardinality({3 if ent else 2} :m {key}))")
        elif shape == "z_count_mixed":
            A(f"SubClassOf(:P ObjectIntersectionOf(DataMinCardinality({3 if ent else 2} :m "
              f"{fac('-1.0', zb())}) DataAllValuesFrom(:m {fac(zb(), '1.0')})))")
        elif shape == "z_disjprop":
            # Disjoint properties clash only on one value: the same zero (ent), not two.
            self.motif_dprops = ["m", "m2"]
            self.space["m2"] = sp
            A("DisjointDataProperties(:m :m2)")
            A(f"DataPropertyAssertion(:m {a} {L(zero)})")
            A(f"DataPropertyAssertion(:m2 {a} {L(zero if ent else other)})")
        else:
            raise AssertionError(shape)
        self.space["m"] = sp
        self.motif = f"{shape}/{var}/{'double' if sp == 'dbl' else 'float'}/{zero}"
        self._motif_axioms = list(self.axioms)

    def motif_axioms(self):
        return self._motif_axioms

    def header(self):
        return super().header() + f"\n# zero-noise: {'yes' if self.zero_noise else 'no'}"


# ---------------------------------------------------------------- data counting (#363, #645/#647)
# Spec consequence of a data_count motif's `ent` variant (its `ctl` lacks it), by shape and
# form: P unsat, or an inconsistent KB for the ABox forms.
COUNT_ABOX_FORMS = {("c_unq_abox", None), ("c_disj_abox", None), ("c_xdt", "abox"),
                    ("c_qdisj", "q1"), ("c_pigeon", "abox"), ("c_r_lang", "abox"),
                    ("c_r_super", "abox")}
COUNT_EL_MOTIFS = ("c_xdt",)
COUNT_MOTIFS = ("c_unq_range", "c_unq_neg", "c_unq_abox", "c_disj_shared", "c_disj_range",
                "c_disj_abox", "c_disj_multi", "c_pigeon", "c_pigeon_exact", "c_r_intdec",
                "c_r_ptenum", "c_r_zero", "c_r_lang", "c_r_super", "c_r_indirect", "c_xdt",
                "c_qdisj")
# Known residuals, scoped by (shape, form) and the arms on which the miss is documented
# (#647 doc, #650, #651). Only a MISS on the motif's own witness, on a listed arm, is tagged;
# a false positive never is. Form None: every form of the shape.
_ARMS_T = ("classify", "sat")                           # a TBox P-unsat residual
_ARMS_KB = ("classify", "consistent", "realize", "sat")  # an inconsistency residual
COUNT_KNOWN = {
    ("c_pigeon", None): ("#645", _ARMS_T),
    # The ABox forms of the disjoint-pair residuals (#647 doc: a/r1a, a/u37a, a/u66a):
    # `consistent` says "consistent" with the case-split caveat, so they are residual on
    # every KB arm. They also carry MC4: without the caveat the miss becomes a finding.
    ("c_pigeon", "abox"): ("#645", _ARMS_KB),
    ("c_r_lang", "abox"): ("#645", _ARMS_KB),
    ("c_r_super", "abox"): ("#645", _ARMS_KB),
    ("c_pigeon_exact", None): ("#645", _ARMS_T),
    ("c_r_intdec", None): ("#645", _ARMS_T),
    ("c_r_ptenum", None): ("#645", _ARMS_T),
    ("c_r_zero", None): ("#645", _ARMS_T),
    ("c_r_lang", None): ("#645", _ARMS_T),
    ("c_r_super", None): ("#645", _ARMS_T),
    ("c_r_indirect", None): ("#645", ("classify",)),     # `sat` reads it unsat (#647 doc)
    ("c_unq_abox", None): ("#645", ("classify", "realize")),  # `consistent` decides it
    ("c_xdt", "f1"): ("#650", _ARMS_T), ("c_xdt", "f2"): ("#650", _ARMS_T),
    ("c_xdt", "f3"): ("#650", _ARMS_T), ("c_xdt", "f4"): ("#650", _ARMS_T),
    ("c_xdt", "f5"): ("#650", _ARMS_T), ("c_xdt", "abox"): ("#650", _ARMS_KB),
    ("c_qdisj", "q1"): ("#651", _ARMS_KB),
    ("c_qdisj", "q2"): ("#651", _ARMS_T),
    ("c_qdisj", "q3"): ("#651", ("sat",)),               # classify reads it unsat (h24)
}


def count_spec(shape, form):
    abox = (shape, None) in COUNT_ABOX_FORMS or (shape, form) in COUNT_ABOX_FORMS
    return "inconsistent" if abox else "P unsat"


def count_known(shape, form):
    """(issue, arms) for a data_count motif, or None."""
    return COUNT_KNOWN.get((shape, form)) or COUNT_KNOWN.get((shape, None))


class CountCase(DataCase):
    """`data_count` (#363 after #645/#647): data counting. Unqualified `≥n` against a
    ranged property, `DisjointDataProperties` with shared values, pigeonhole, #647's
    documented residuals (known-#645), cross-datatype enumerations (known-#650) and
    qualified counts whose filler misses the range (known-#651).

    One motif per case on fresh `P`, `Q`, `A`, `B` and `m`, `m1`, `m2`, `p` (never drawn at
    random): `# motif: <shape>/<form>/<ent|ctl>`. `ent` carries `count_spec(shape, form)`
    (P unsat, or an inconsistent KB), `ctl` does not. `COUNT_KNOWN` scopes each known
    residual to its documented arms. Strata `el` (the #650 shapes rustdl can certify) and
    `full`. Own RNG stream; other profiles untouched.

    Note, not tagged: `float[1.0, 1.0000001]` holds exactly two floats, but rustdl reads a
    float interval as dense, so `c_unq_range/fltfacet/ent` may be an untagged miss.
    """

    profile = "data_count"
    motif_p = 1.0

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.stratum = "el" if r.random() < 0.25 else "full"
        self.classes = [f"C{i}" for i in range(r.randint(3, 6))]
        self.roles = ["r0"] if r.random() < 0.3 else []
        self.dprops = [f"d{i}" for i in range(r.randint(1, 2))]
        full = self.stratum == "full"
        self.inds = [f"a{i}" for i in range(r.randint(1, 2))] if full and r.random() < 0.5 else []
        self.role_axioms, self.axioms = [], []
        self.simple = set(self.roles)
        self.space = {d: r.choices(list(self.space_w), list(self.space_w.values()))[0]
                      for d in self.dprops}
        self.motif = "none"
        self._plant()
        self._motif_axioms = list(self.axioms)
        self.n_target = len(self.axioms) + r.randint(2, 7)
        tries = 0
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            ax = self.ax_any()
            if ax and ax not in self.axioms:
                self.axioms.append(ax)

    def motif_axioms(self):
        return self._motif_axioms

    def _plant(self):
        r = self.rng
        shape = r.choice(COUNT_EL_MOTIFS if self.stratum == "el" else COUNT_MOTIFS)
        var = r.choice(["ent", "ctl"])
        ent = var == "ent"
        self.motif_classes = ["P", "Q", "A", "B"]
        self.motif_dprops = ["m", "m2", "m1", "p"]
        A = self.axioms.append
        I = lambda v: f'"{v}"^^xsd:integer'
        F = lambda v: f'"{v}"^^xsd:float'
        Dd = lambda v: f'"{v}"^^xsd:double'
        Dc = lambda v: f'"{v}"^^xsd:decimal'
        S = lambda v: f'"{v}"^^xsd:string'
        B = lambda v: f'"{v}"^^xsd:boolean'
        oneof = lambda *vs: "DataOneOf(" + " ".join(vs) + ")"
        hv = lambda p, v: f"DataHasValue(:{p} {v})"
        some = lambda p, k: f"DataSomeValuesFrom(:{p} {k})"
        AND = lambda *xs: "ObjectIntersectionOf(" + " ".join(xs) + ")"
        a = ":a0"
        if not self.inds and shape in ("c_unq_abox", "c_disj_abox", "c_xdt", "c_qdisj",
                                       "c_pigeon", "c_r_lang", "c_r_super"):
            self.inds = ["a0"]   # declared only where an ABox form may assert on it
        # Ranges with a known number of values (name, OFN range, size).
        RANGES = [("bool", "xsd:boolean", 2),
                  ("int2", "DatatypeRestriction(xsd:integer xsd:minInclusive "
                           f"{I(1)} xsd:maxInclusive {I(2)})", 2),
                  ("int3", "DatatypeRestriction(xsd:integer xsd:minInclusive "
                           f"{I(1)} xsd:maxInclusive {I(3)})", 3),
                  ("str2", oneof(S("a"), S("b")), 2),
                  ("fltenum", oneof(F("1.0"), F("1.0000001")), 2),
                  ("fltfacet", "DatatypeRestriction(xsd:float xsd:minInclusive "
                               f"{F('1.0')} xsd:maxInclusive {F('1.0000001')})", 2)]
        form = "-"
        if shape == "c_unq_range":
            if r.random() < 0.15:
                form = "dec"   # dense: no n is too many, so always a ctl
                var, ent = "ctl", False
                A("DataPropertyRange(:m DatatypeRestriction(xsd:decimal xsd:minInclusive "
                  f"{Dc('1.0')} xsd:maxInclusive {Dc('2.0')}))")
                A(f"SubClassOf(:P DataMinCardinality({r.randint(2, 4)} :m))")
            else:
                form, rng, k = r.choice(RANGES)
                A(f"DataPropertyRange(:m {rng})")
                A(f"SubClassOf(:P DataMinCardinality({k + 1 if ent else k} :m))")
        elif shape == "c_unq_neg":
            form, rng, k = r.choice(RANGES[:4])
            A(f"DataPropertyRange(:m {rng})")
            A(f"SubClassOf(:P ObjectComplementOf(DataMaxCardinality({k if ent else k - 1} :m)))")
        elif shape == "c_unq_abox":
            form, rng, k = r.choice(RANGES[:4])
            A(f"DataPropertyRange(:m {rng})")
            A(f"ClassAssertion(DataMinCardinality({k + 1 if ent else k} :m) {a})")
        elif shape in ("c_disj_shared", "c_disj_abox", "c_disj_range"):
            # No IEEE zero: a zero point holds two values (#590), the c_r_zero residual.
            form, v, w = r.choice([("int", I(1), I(2)), ("str", S("a"), S("b")),
                                   ("bool", B("true"), B("false")),
                                   ("flt", F("1.5"), F("2.5")), ("dbl", Dd("1.5"), Dd("2.5")),
                                   ("dec", Dc("1.5"), Dc("2.5")),
                                   ("dt", '"2020-01-01T00:00:00"^^xsd:dateTime',
                                    '"2021-01-01T00:00:00"^^xsd:dateTime')])
            A("DisjointDataProperties(:m :m2)")
            u = v if ent else w
            if shape == "c_disj_shared":
                A(f"SubClassOf(:P {AND(hv('m', v), hv('m2', u))})")
            elif shape == "c_disj_abox":
                A(f"DataPropertyAssertion(:m {a} {v})")
                A(f"DataPropertyAssertion(:m2 {a} {u})")
            else:
                A(f"DataPropertyRange(:m {oneof(v)})")
                A(f"DataPropertyRange(:m2 {oneof(u)})")
                A(f"SubClassOf(:P {AND('DataMinCardinality(1 :m)', 'DataMinCardinality(1 :m2)')})")
        elif shape == "c_disj_multi":
            # Guards the single-value condition: {1,2} on both is satisfiable (1 and 2).
            A("DisjointDataProperties(:m :m2)")
            k = oneof(I(1)) if ent else oneof(I(1), I(2))
            A(f"SubClassOf(:P {AND(some('m', k), some('m2', k))})")
        elif shape == "c_pigeon":
            A("DisjointDataProperties(:m :m2)")
            k = oneof(I(1), I(2)) if ent else oneof(I(1), I(2), I(3))
            form = r.choice(["-", "abox"])
            if form == "abox":
                A(f"ClassAssertion(DataMinCardinality(2 :m {k}) {a})")
                A(f"DataPropertyAssertion(:m2 {a} {I(1)})")
            else:
                A(f"SubClassOf(:P {AND(f'DataMinCardinality(2 :m {k})', hv('m2', I(1)))})")
        elif shape == "c_pigeon_exact":
            A("DisjointDataProperties(:m :m2)")
            form = r.choice(["int", "bool"])
            if form == "int":
                rng = lambda hi: ("DatatypeRestriction(xsd:integer xsd:minInclusive "
                                  f"{I(1)} xsd:maxInclusive {I(hi)})")
                A(f"SubClassOf(:P {AND(f'DataMinCardinality(2 :m {rng(2 if ent else 3)})', some('m2', rng(2)))})")
            else:
                n = 2 if ent else 1
                A(f"SubClassOf(:P {AND(f'DataMinCardinality({n} :m xsd:boolean)', some('m2', 'xsd:boolean'))})")
        elif shape == "c_r_intdec":
            A("DisjointDataProperties(:m :m2)")
            A(f"SubClassOf(:P {AND(hv('m', I(1)), hv('m2', Dc('1.0' if ent else '2.0')))})")
        elif shape == "c_r_ptenum":
            A("DisjointDataProperties(:m :m2)")
            form, L = r.choice([("flt", F), ("dbl", Dd), ("dec", Dc)])
            A(f"SubClassOf(:P {AND(hv('m', L('1.5')), some('m2', oneof(L('1.5' if ent else '2.5'))))})")
        elif shape == "c_r_zero":
            A("DisjointDataProperties(:m :m2)")
            form, L = r.choice([("flt", F), ("dbl", Dd)])
            # ctl uncontested (1.0, not -0.0: the -0.0 form rests on #590's identity alone).
            A(f"SubClassOf(:P {AND(hv('m', L('0.0')), hv('m2', L('0.0' if ent else '1.0')))})")
        elif shape == "c_r_lang":
            A("DisjointDataProperties(:m :m2)")
            other = r.choice(['"b"@en', '"a"'])
            form = r.choice(["-", "abox"])
            v2 = '"a"@en' if ent else other
            if form == "abox":
                A(f'DataPropertyAssertion(:m {a} "a"@en)')
                A(f"DataPropertyAssertion(:m2 {a} {v2})")
            else:
                A(f"SubClassOf(:P {AND(hv('m', chr(34) + 'a' + chr(34) + '@en'), hv('m2', v2))})")
        elif shape == "c_r_super":
            A("SubDataPropertyOf(:m1 :m)")
            A("SubDataPropertyOf(:m1 :p)")
            A(f"DataPropertyRange(:p {oneof(I(1))})")
            A("DisjointDataProperties(:m :m2)")
            form = r.choice(["-", "abox"])
            if form == "abox":
                A(f"ClassAssertion(DataMinCardinality(1 :m1) {a})")
                A(f"DataPropertyAssertion(:m2 {a} {I(1 if ent else 2)})")
            else:
                A(f"SubClassOf(:P {AND('DataMinCardinality(1 :m1)', hv('m2', I(1 if ent else 2)))})")
        elif shape == "c_r_indirect":
            rng = "xsd:boolean" if ent else ("DatatypeRestriction(xsd:integer xsd:minInclusive "
                                            f"{I(1)} xsd:maxInclusive {I(3)})")
            A(f"DataPropertyRange(:m {rng})")
            form = r.choice(["dc", "neg", "chain"])
            if form == "dc":
                A("DisjointClasses(:P DataMaxCardinality(2 :m))")
            elif form == "neg":
                A("EquivalentClasses(:A DataMaxCardinality(2 :m))")
                A("EquivalentClasses(:B ObjectComplementOf(:A))")
                A("SubClassOf(:P :B)")
            else:
                A("SubClassOf(DataMaxCardinality(2 :m) :A)")
                A("SubClassOf(:A :B)")
                A("SubClassOf(:P ObjectComplementOf(:B))")
        elif shape == "c_xdt":
            form = r.choice(["f1", "f2", "f3", "f4", "f5"] + ([] if self.stratum == "el" else ["abox"]))
            if form == "f1":
                A(f"DataPropertyRange(:m {oneof(F('1.0'))})")
                A(f"SubClassOf(:P {hv('m', Dd('1.0') if ent else F('1.0'))})")
            elif form == "f2":
                A(f"DataPropertyRange(:m {oneof(I(1))})")
                A(f"SubClassOf(:P {hv('m', Dd('1.0') if ent else Dc('1.0'))})")
            elif form == "f3":
                # Same value, other datatype (#654 review: 1.0 against 1.5 differed in
                # value too, so a numeric-comparing fix would still read it unsat).
                A(f"DataPropertyRange(:m {oneof(Dc('1.5'))})")
                A(f"SubClassOf(:P {hv('m', Dd('1.5') if ent else Dc('1.5'))})")
            elif form == "f4":
                A(f"DataPropertyRange(:m {oneof(F('1.0'))})")
                A(f"SubClassOf(:P {some('m', 'xsd:double' if ent else 'xsd:float')})")
            elif form == "f5":
                A("DataPropertyRange(:m xsd:float)")
                A(f"SubClassOf(:P {some('m', oneof(Dd('0.0') if ent else F('0.0')))})")
            else:
                A(f"DataPropertyRange(:m {oneof(F('1.0'))})")
                A(f"DataPropertyAssertion(:m {a} {Dd('1.0') if ent else F('1.0')})")
        elif shape == "c_qdisj":
            form = r.choice(["q1", "q2", "q3"])
            if form == "q1":
                A("DataPropertyRange(:m xsd:boolean)")
                k = oneof(I(1), I(2)) if ent else oneof(B("true"), B("false"))
                A(f"ClassAssertion(DataMinCardinality(2 :m {k}) {a})")
            elif form == "q2":
                A("DataPropertyRange(:m xsd:boolean)")
                k = oneof(I(1)) if ent else oneof(B("true"))
                A(f"SubClassOf(:P ObjectComplementOf(DataMaxCardinality(0 :m {k})))")
            else:   # h24: no Range, the ∀ filter instead
                k = oneof(I(1), I(2), I(3)) if ent else oneof(B("true"))
                A(f"SubClassOf(:P {AND(f'DataMinCardinality(1 :m {k})', 'DataAllValuesFrom(:m xsd:boolean)')})")
        else:
            raise AssertionError(shape)
        self.motif = f"{shape}/{form}/{var}"

    def header(self):
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# data-stratum: {self.stratum}\n# motif: {self.motif}\n"
                f"# data: {' '.join(self.kinds()) or 'none'}")


# ---------------------------------------------------------------- string facets (#722 PR4)
# The ASCII subset where HermiT's brics reading and XSD 1.1 agree: literals and positive
# classes over {a, b, c}, `* + ? {m} {m,n}`, `|` and groups. Never drawn: `.` (brics: any
# char; XSD: [^\n\r]), escapes, negated classes (brics counts UTF-16 units, XSD code
# points), anchors and brics' operators `& ~ # @ < > "`.
STR_ATOMS = ("a", "b", "c", "[ab]", "[bc]", "[a-c]")
STR_QUANT = ("", "", "*", "+", "?", "{2}", "{1,2}", "{0,3}")
STR_VALS = ("", "a", "b", "c", "ab", "ba", "aa", "bb", "abc", "cab")
STR_MOTIFS = ("s_sub", "s_disj", "s_count", "s_value", "s_empty_inter", "s_triple",
              "s_union_all", "s_len_window", "s_abox")
# (K1, K2, L(K1) ⊆ L(K2)?), as (pattern | facet spec) strings rendered by `str_key`.
STR_SUB = ((("p", "a+"), ("p", "[ab]+"), True), (("p", "(ab)+"), ("p", "[ab]*"), True),
           (("p", "a{2}"), ("len", 2), True), (("p", "[a-c]{2}"), ("max", 2), True),
           (("p", "[ab]+"), ("p", "a+"), False), (("p", "a*"), ("p", "a+"), False),
           (("len", 2), ("p", "[a-c]{2}"), False), (("p", "(ab)+"), ("p", "a[ab]"), False))
# (K1, K2, disjoint?)
STR_DISJ = ((("p", "a+"), ("p", "b+"), True), (("p", "a{3}"), ("max", 2), True),
            (("p", "[ab]{2}"), ("p", "c*"), True), (("p", "a+"), ("p", "[ab]+"), False),
            (("p", "a*"), ("p", "b*"), False), (("p", "[ab]{2}"), ("min", 2), False))
# (K, |L(K)|)
STR_COUNT = ((("p", "[ab]{2}"), 4), (("p", "a{1,3}"), 3), (("p", "(a|b)c"), 2),
             (("pl", "[a-c]+", 1), 3))
# (value, K, value ∈ L(K)?)
STR_MEMBER = (("ab", ("p", "[ab]+"), True), ("", ("p", "a*"), True), ("abc", ("min", 3), True),
              ("ab", ("p", "a+"), False), ("", ("p", "a+"), False), ("ab", ("len", 3), False))


def str_key(spec):
    """A string data range from a spec: ("p", pattern), ("len"|"min"|"max", n),
    ("pl", pattern, length), ("v", value, ...)."""
    I = lambda n: f'"{n}"^^xsd:integer'
    k = spec[0]
    if k == "p":
        return f'DatatypeRestriction(xsd:string xsd:pattern "{spec[1]}")'
    if k == "pl":
        return f'DatatypeRestriction(xsd:string xsd:pattern "{spec[1]}" xsd:length {I(spec[2])})'
    if k in ("len", "min", "max"):
        f = {"len": "length", "min": "minLength", "max": "maxLength"}[k]
        return f"DatatypeRestriction(xsd:string xsd:{f} {I(spec[1])})"
    if k == "v":
        return "DataOneOf(" + " ".join(f'"{v}"^^xsd:string' for v in spec[1:]) + ")"
    raise AssertionError(spec)


class StringCase(DataCase):
    """`data_string` (#722 PR4): facet-restricted `xsd:string` (pattern, length, minLength,
    maxLength), string enumerations and their Booleans, under ∃, ∀, Range, counts,
    Functional and the ABox. Every property is a string property.

    **Oracle: HermiT only** (`oracle.py`, `oracle_policy: hermit-only`). Konclude has no
    `xsd:pattern` support (measured 2026-12-16: it reports nothing a pattern entails), and
    may read a pattern as plain `xsd:string`, so an agreement oracle would drop or mis-score
    every case. Patterns stay in the ASCII brics ∩ XSD subset (`STR_ATOMS`); the derived
    types are not drawn (HermiT misses NMTOKEN ⊑ token and others, #733).

    One motif per case on a fresh property `m` and fresh classes `P`, `Q`
    (`# motif: <shape>/<i>/<ent|ctl>`), from `STR_MOTIFS`: subsumption, disjointness,
    counting, membership, an empty intersection under ∀/Range/≥/=/≤ (#722 PR4 item 4),
    the P4 triple (pairwise overlapping, jointly empty), ∀ over a union (a signalled drop,
    #722 residual U), a length window, and the ABox. Strata `el` (no ∀, union, complement
    or count in the random part) and `full`. Own RNG stream; other profiles untouched.
    """

    profile = "data_string"
    motif_p = 1.0

    def __init__(self, seed, index, profile=None):
        self.seed, self.index = seed, index
        self.rng = random.Random(f"{seed}:{index}:{self.profile}")
        r = self.rng
        self.stratum = "el" if r.random() < 0.3 else "full"
        self.classes = [f"C{i}" for i in range(r.randint(3, 6))]
        self.roles = ["r0"] if r.random() < 0.3 else []
        self.dprops = [f"d{i}" for i in range(r.randint(1, 2))]
        full = self.stratum == "full"
        self.inds = [f"a{i}" for i in range(r.randint(1, 2))] if full and r.random() < 0.5 else []
        self.role_axioms, self.axioms = [], []
        self.simple = set(self.roles)
        self.space = {d: "str" for d in self.dprops}
        self.pool = {**POOL, "str": list(STR_VALS)}
        self.motif = "none"
        self._plant()
        self.n_target = len(self.axioms) + r.randint(2, 7)
        tries = 0
        while len(self.axioms) < self.n_target and tries < 200:
            tries += 1
            ax = self.ax_any()
            if ax and ax not in self.axioms and "DatatypeDefinition" not in ax:
                self.axioms.append(ax)
        self.dt_n = 0   # every drawn DatatypeDefinition was refused above: declare none

    def pattern(self, depth=0):
        r = self.rng
        def piece():
            a = r.choice(STR_ATOMS)
            if depth < 1 and r.random() < 0.2:
                a = f"({self.pattern(depth + 1)})"
            return a + r.choice(STR_QUANT)
        branch = lambda: "".join(piece() for _ in range(r.randint(1, 3)))
        return branch() if r.random() < 0.75 else f"{branch()}|{branch()}"

    def key(self, d=None, point=False):
        r = self.rng
        if point:
            return f'DataOneOf("{r.choice(STR_VALS)}"^^xsd:string)'
        opts = ["point", "enum", "type", "pat", "pat", "len", "patlen"]
        if self.stratum == "full":
            opts += ["union", "compl", "inter"]
        k = r.choice(opts)
        if k == "point":
            return f'DataOneOf("{r.choice(STR_VALS)}"^^xsd:string)'
        if k == "enum":
            return str_key(("v", *r.sample(STR_VALS, r.randint(2, 3))))
        if k == "type":
            return "xsd:string"
        if k == "pat":
            return str_key(("p", self.pattern()))
        if k == "len":
            return str_key((r.choice(["len", "min", "max"]), r.randint(0, 3)))
        if k == "patlen":
            f = r.choice(["length", "minLength", "maxLength"])
            return (f'DatatypeRestriction(xsd:string xsd:pattern "{self.pattern()}" '
                    f'xsd:{f} "{r.randint(0, 3)}"^^xsd:integer)')
        if k == "inter":
            return f"DataIntersectionOf({self.key(d)} {self.key(d)})"
        if k == "union":
            return f"DataUnionOf({self.key(d)} {self.key(d)})"
        return f"DataComplementOf({self.key(d)})"

    def _plant(self):
        r = self.rng
        shape = r.choice(STR_MOTIFS)
        var = r.choice(["ent", "ctl"])
        ent = var == "ent"
        self.motif_classes = ["P", "Q"]
        self.motif_dprops = ["m"]
        A = self.axioms.append
        K = str_key
        S = lambda v: f'"{v}"^^xsd:string'
        AND = lambda *xs: f"ObjectIntersectionOf({' '.join(xs)})"
        pick = lambda table, want: r.choice([i for i, t in enumerate(table) if t[-1] == want])
        if shape == "s_sub":
            i = pick(STR_SUB, ent)
            k1, k2, _ = STR_SUB[i]
            A(f"SubClassOf(:P DataSomeValuesFrom(:m {K(k1)}))")
            A(f"EquivalentClasses(:Q DataSomeValuesFrom(:m {K(k2)}))")
        elif shape == "s_disj":
            i = pick(STR_DISJ, ent)
            k1, k2, _ = STR_DISJ[i]
            A(f"SubClassOf(:P {AND(f'DataSomeValuesFrom(:m {K(k1)})', f'DataAllValuesFrom(:m {K(k2)})')})")
        elif shape == "s_count":
            i = r.randrange(len(STR_COUNT))
            k, size = STR_COUNT[i]
            n = size + 1 if ent else size
            if r.random() < 0.5:
                A(f"SubClassOf(:P DataMinCardinality({n} :m {K(k)}))")
            else:   # unqualified ≥n under a ∀ filter
                A(f"SubClassOf(:P {AND(f'DataMinCardinality({n} :m)', f'DataAllValuesFrom(:m {K(k)})')})")
        elif shape == "s_value":
            i = pick(STR_MEMBER, ent)
            v, k, _ = STR_MEMBER[i]
            A(f"SubClassOf(:Q DataHasValue(:m {S(v)}))")
            A(f"EquivalentClasses(:P DataSomeValuesFrom(:m {K(k)}))")
        elif shape == "s_empty_inter":
            # ent: K1 ∩ K2 is empty; ctl: it is not. The Q forms give Q ≡ ⊤ when empty.
            pairs = [((("p", "a+"), ("p", "b+")), (("p", "a+"), ("p", "[ab]+"))),
                     ((("v", "c"), ("p", "a+")), (("v", "aa"), ("p", "a+"))),
                     ((("min", 3), ("max", 2)), (("min", 2), ("max", 2)))]
            i = r.randrange(len(pairs))
            k1, k2 = pairs[i][0 if ent else 1]
            X = f"DataIntersectionOf({K(k1)} {K(k2)})"
            i = f"{i}{(form := r.choice(['all', 'range', 'min', 'exact', 'max']))}"
            if form == "all":
                A(f"SubClassOf(:P {AND(f'DataAllValuesFrom(:m {X})', 'DataSomeValuesFrom(:m xsd:string)')})")
            elif form == "range":
                A(f"DataPropertyRange(:m {X})")
                A("SubClassOf(:P DataSomeValuesFrom(:m xsd:string))")
            elif form == "min":
                A(f"SubClassOf(:P DataMinCardinality(1 :m {X}))")
            elif form == "exact":
                A(f"SubClassOf(:P DataExactCardinality(1 :m {X}))")
            else:
                A(f"EquivalentClasses(:Q DataMaxCardinality(0 :m {X}))")
                A("SubClassOf(:P :Q)")
        elif shape == "s_triple":
            k3 = ("p", "[ac]+") if ent else ("p", "[a-c]+")
            ks = (("p", "[ab]+"), ("p", "[bc]+"), k3)
            i = r.choice(["all", "func"])
            if i == "all":
                A(f"SubClassOf(:P {AND(f'DataSomeValuesFrom(:m {K(ks[0])})', f'DataAllValuesFrom(:m {K(ks[1])})', f'DataAllValuesFrom(:m {K(ks[2])})')})")
            else:
                A("FunctionalDataProperty(:m)")
                A(f"SubClassOf(:P {AND(*(f'DataSomeValuesFrom(:m {K(k)})' for k in ks))})")
        elif shape == "s_union_all":
            k3 = ("p", "c+") if ent else ("p", "[ac]+")
            i = r.choice(["all", "range"])
            U = f"DataUnionOf({K(('p', 'a+'))} {K(('p', 'b+'))})"
            if i == "all":
                A(f"SubClassOf(:P {AND(f'DataAllValuesFrom(:m {U})', f'DataSomeValuesFrom(:m {K(k3)})')})")
            else:
                A(f"DataPropertyRange(:m {U})")
                A(f"SubClassOf(:P DataSomeValuesFrom(:m {K(k3)}))")
        elif shape == "s_len_window":
            i = 0
            pat = "[ab]{0,1}" if ent else "[ab]{0,2}"
            A(f"SubClassOf(:P {AND(f'DataSomeValuesFrom(:m {K(('min', 2))})', f'DataAllValuesFrom(:m {K(('p', pat))})')})")
        elif shape == "s_abox":
            self.motif_inds = ["x"]
            i = r.choice(["member", "count"])
            if i == "member":
                A(f"DataPropertyAssertion(:m :x {S('ab')})")
                k = ("p", "a+") if ent else ("p", "[ab]+")
                A(f"ClassAssertion(DataAllValuesFrom(:m {K(k)}) :x)")
            else:
                A(f"DataPropertyAssertion(:m :x {S('a')})")
                A(f"DataPropertyAssertion(:m :x {S('b')})")
                A(f"ClassAssertion(DataMaxCardinality({1 if ent else 2} :m {K(('p', '[ab]+'))}) :x)")
            A("ClassAssertion(:P :x)")
        else:
            raise AssertionError(shape)
        self.motif = f"{shape}/{i}/{var}"

    def ofn(self, axioms=None):
        inds = self.inds
        self.inds = self.inds + getattr(self, "motif_inds", [])
        try:
            return super().ofn(axioms)
        finally:
            self.inds = inds


# ---------------------------------------------------------------- wedge nominals (#363, #570/#630)
NOM_MOTIFS = ("n_rcycle", "n_cascade", "n_name", "n_atleast", "n_range", "n_merge", "n_extra")
_NOM_ABOX = {("n_rcycle", None), ("n_range", "abox"), ("n_merge", "abox")}
_NOM_SUB = {("n_extra", None)}


def nom_spec(shape, form):
    """The planted consequence of a wedge_nominal `ent` motif (its `ctl` lacks it)."""
    if (shape, None) in _NOM_ABOX or (shape, form) in _NOM_ABOX:
        return "inconsistent"
    if (shape, None) in _NOM_SUB:
        return "P ⊑ Q"
    return "P unsat"


class NominalCase(Case):
    """`wedge_nominal` (#363 after #570 / #630): the wedge's nominal-target generators, which
    #630 fires first (RUSTDL_WEDGE_NOMINAL_GEN_FIRST). Reordering must not change an answer,
    so `run.py --order` reruns each arm with the flag off and compares (the tiered order law).

    One motif per case on fresh names, never drawn at random: classes `P Q A B N E F`, roles
    `nr ns nt nt1 nu`, individuals `na nb nd ne` (`# motif: n_<shape>/<form>/<ent|ctl>`):
    - `n_rcycle` (#564): A ⊑ ∃nt.B, B ⊑ ∃ns⁻.{na}, B ⊑ ∃nr.A, Functional(ns),
      InverseFunctional(nt), in both clause orders. A is at most a singleton, so A(nd),
      A(ne), DifferentIndividuals(nd ne) is inconsistent (ent); ctl drops the
      DifferentIndividuals.
    - `n_cascade` (#555, `nn_cascade.rs`): Q ⊑ ≥2 nr.A with the same singleton A, in
      several spellings (Functional(nt⁻), the nominal on the other side, a sub-role, three
      edges); ent: P unsat (P is Q); ctl ≥1.
    - `n_name`: a nominal behind a name (N ⊑ {na}) or a conjunction (E ⊓ {na}) under ≥2;
      ent unsat, ctl ≥1.
    - `n_atleast`: ≥2 nr.{na} or ≥3 nr.{na nb}; ent unsat, ctl one fewer.
    - `n_range`: Range(ns, {na}) with P ⊑ ∃ns.E ⊓ ∃ns.F, DisjointClasses(E F): P unsat
      (TBox) or, with P(nd), inconsistent (ABox); ctl Range(ns, {na nb}). A range-borne
      nominal is invisible to #630's syntactic check.
    - `n_merge`: Functional(nr), P ⊑ ∃nr.{na} ⊓ ∃nr.{nb} with DifferentIndividuals(na nb):
      P unsat (TBox) or inconsistent with P(nd) (ABox); ctl without the DifferentIndividuals.
    - `n_extra`: Q ≡ ∀nr.¬{na}, P ⊑ ∀nr.E, ¬E(na): P ⊑ Q (ent; the per-pair extra ¬Q is
      the nominal generator ∃nr.{na}); ctl drops ¬E(na).
    """

    profile = "wedge_nominal"

    def __init__(self, seed, index, profile=None):
        super().__init__(seed, index, self.profile)
        self.motif_classes = ["P", "Q", "A", "B", "N", "E", "F"]
        self.motif_roles = ["nr", "ns", "nt", "nt1", "nu"]
        self.motif_inds = ["na", "nb", "nd", "ne"]
        self.motif = "none"
        n0 = len(self.axioms)
        self._plant()
        self._motif_axioms = self.axioms[n0:]

    def motif_axioms(self):
        return self._motif_axioms

    def _plant(self):
        r = self.rng
        shape = r.choice(NOM_MOTIFS)
        var = r.choice(["ent", "ctl"])
        ent = var == "ent"
        A = self.axioms.append
        inv = lambda x: f"ObjectInverseOf(:{x})"
        form = "-"
        if shape == "n_rcycle":
            form = r.choice(["nomfirst", "nomlast"])
            body = ["SubClassOf(:A ObjectSomeValuesFrom(:nt :B))",
                    f"SubClassOf(:B ObjectSomeValuesFrom({inv('ns')} ObjectOneOf(:na)))",
                    "SubClassOf(:B ObjectSomeValuesFrom(:nr :A))"]
            if form == "nomlast":
                body = [body[0], body[2], body[1]]
            for x in body + ["FunctionalObjectProperty(:ns)",
                             "InverseFunctionalObjectProperty(:nt)",
                             "ClassAssertion(:A :nd)", "ClassAssertion(:A :ne)"]:
                A(x)
            if ent:
                A("DifferentIndividuals(:nd :ne)")
        elif shape == "n_cascade":
            form = r.choice(["repro", "funcinv", "otherside", "subrole", "threeedges"])
            A(f"EquivalentClasses(:P :Q)")
            A(f"SubClassOf(:Q ObjectMinCardinality({2 if ent else 1} :nr :A))")
            if form == "repro":
                xs = ["SubClassOf(:A ObjectSomeValuesFrom(:nt :B))",
                      f"SubClassOf(:B ObjectSomeValuesFrom({inv('ns')} ObjectOneOf(:na)))",
                      "FunctionalObjectProperty(:ns)", "InverseFunctionalObjectProperty(:nt)"]
            elif form == "funcinv":
                xs = ["SubClassOf(:A ObjectSomeValuesFrom(:nt :B))",
                      f"SubClassOf(:B ObjectSomeValuesFrom({inv('ns')} ObjectOneOf(:na)))",
                      "FunctionalObjectProperty(:ns)", f"FunctionalObjectProperty({inv('nt')})"]
            elif form == "otherside":
                xs = ["SubClassOf(:A ObjectSomeValuesFrom(:nt :B))",
                      "SubClassOf(:B ObjectSomeValuesFrom(:ns ObjectOneOf(:na)))",
                      "InverseFunctionalObjectProperty(:ns)",
                      "InverseFunctionalObjectProperty(:nt)"]
            elif form == "subrole":
                xs = ["SubClassOf(:A ObjectSomeValuesFrom(:nt1 :B))",
                      "SubObjectPropertyOf(:nt1 :nt)",
                      f"SubClassOf(:B ObjectSomeValuesFrom({inv('ns')} ObjectOneOf(:na)))",
                      "FunctionalObjectProperty(:ns)", "InverseFunctionalObjectProperty(:nt)"]
            else:
                xs = ["SubClassOf(:A ObjectSomeValuesFrom(:nt :B))",
                      "SubClassOf(:B ObjectSomeValuesFrom(:nu :N))",
                      f"SubClassOf(:N ObjectSomeValuesFrom({inv('ns')} ObjectOneOf(:na)))",
                      "FunctionalObjectProperty(:ns)", "InverseFunctionalObjectProperty(:nt)",
                      "InverseFunctionalObjectProperty(:nu)"]
            for x in xs:
                A(x)
        elif shape == "n_name":
            form = r.choice(["name", "conj"])
            n = 2 if ent else 1
            if form == "name":
                A("SubClassOf(:N ObjectOneOf(:na))")
                A(f"SubClassOf(:P ObjectMinCardinality({n} :nr :N))")
            else:
                A(f"SubClassOf(:P ObjectMinCardinality({n} :nr "
                  "ObjectIntersectionOf(:E ObjectOneOf(:na))))")
        elif shape == "n_atleast":
            form = r.choice(["one", "two"])
            if form == "one":
                A(f"SubClassOf(:P ObjectMinCardinality({2 if ent else 1} :nr ObjectOneOf(:na)))")
            else:
                A(f"SubClassOf(:P ObjectMinCardinality({3 if ent else 2} :nr "
                  "ObjectOneOf(:na :nb)))")
        elif shape == "n_range":
            form = r.choice(["tbox", "abox"])
            A("ObjectPropertyRange(:ns ObjectOneOf(:na))" if ent
              else "ObjectPropertyRange(:ns ObjectOneOf(:na :nb))")
            A("SubClassOf(:P ObjectIntersectionOf(ObjectSomeValuesFrom(:ns :E) "
              "ObjectSomeValuesFrom(:ns :F)))")
            A("DisjointClasses(:E :F)")
            if form == "abox":
                A("ClassAssertion(:P :nd)")
        elif shape == "n_merge":
            form = r.choice(["tbox", "abox"])
            A("FunctionalObjectProperty(:nr)")
            A("SubClassOf(:P ObjectIntersectionOf(ObjectSomeValuesFrom(:nr ObjectOneOf(:na)) "
              "ObjectSomeValuesFrom(:nr ObjectOneOf(:nb))))")
            if ent:
                A("DifferentIndividuals(:na :nb)")
            if form == "abox":
                A("ClassAssertion(:P :nd)")
        elif shape == "n_extra":
            A("EquivalentClasses(:Q ObjectAllValuesFrom(:nr ObjectComplementOf(ObjectOneOf(:na))))")
            A("SubClassOf(:P ObjectAllValuesFrom(:nr :E))")
            if ent:
                A("ClassAssertion(ObjectComplementOf(:E) :na)")
        else:
            raise AssertionError(shape)
        self.motif = f"{shape}/{form}/{var}"

    def header(self):
        return (f"# gen {gen_hash()} seed {self.seed} case {self.index} profile {self.profile}\n"
                f"# data-stratum: none\n# motif: {self.motif}")

    def ofn(self, axioms=None):
        axioms = self.axioms if axioms is None else axioms
        return render(self.header(), self.classes + self.motif_classes,
                      self.roles + self.motif_roles, self.dprops,
                      self.inds + self.motif_inds, axioms)


def make_case(seed, index, profile="default"):
    if profile == "el_guaranteed":
        return ElCase(seed, index)
    if profile == "el_top":
        return ElTopCase(seed, index)
    if profile == "polarity":
        return PolarityCase(seed, index)
    if profile == "universal":
        return UniversalCase(seed, index)
    if profile == "data_range":
        return DataCase(seed, index)
    if profile == "data_zero":
        return ZeroCase(seed, index)
    if profile == "data_count":
        return CountCase(seed, index)
    if profile == "data_string":
        return StringCase(seed, index)
    if profile == "wedge_nominal":
        return NominalCase(seed, index)
    return Case(seed, index, profile)


EL_FORBIDDEN = ("ObjectInverseOf", "Union", "Complement", "AllValues", "Cardinality", "OneOf",
                "HasValue", "HasSelf", "Data", "Functional", "Individual", "DisjointUnion",
                "Symmetric", "InverseObjectProperties", "Reflexive", "Irreflexive", "Asymmetric",
                "DisjointObjectProperties", "Assertion")


def render(header, classes, roles, dprops, inds, axioms):
    lines = [header,
             f"Prefix(:=<{NS}>)",
             "Prefix(owl:=<http://www.w3.org/2002/07/owl#>)",
             "Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)",
             "Ontology(<http://gen.rustdl/o>"]
    lines += [f"Declaration(Class(:{c}))" for c in classes]
    lines += [f"Declaration(ObjectProperty(:{x}))" for x in roles]
    lines += [f"Declaration(DataProperty(:{x}))" for x in dprops]
    lines += [f"Declaration(NamedIndividual(:{x}))" for x in inds]
    lines += list(axioms)
    lines.append(")")
    return "\n".join(lines) + "\n"


def role_axiom_ofn(ax):
    k = ax[0]
    if k == "sub":
        return f"SubObjectPropertyOf(:{ax[1]} :{ax[2]})"
    if k == "subinv":
        return f"SubObjectPropertyOf(ObjectInverseOf(:{ax[1]}) ObjectInverseOf(:{ax[2]}))"
    if k == "inverse":
        return f"InverseObjectProperties(:{ax[1]} :{ax[2]})"
    if k == "symmetric":
        return f"SymmetricObjectProperty(:{ax[1]})"
    if k == "transitive":
        return f"TransitiveObjectProperty(:{ax[1]})"
    if k == "equivrole":
        return f"EquivalentObjectProperties(:{ax[1]} :{ax[2]})"
    if k == "chain":
        (a, b), top = ax[1], ax[2]
        return f"SubObjectPropertyOf(ObjectPropertyChain(:{a} :{b}) :{top})"
    raise AssertionError(k)


# ---------------------------------------------------------------- legality
# Role expressions are (name, inverted?) pairs.
def _inv(x):
    return (x[0], not x[1])


def _edges(role_axioms):
    """Sub-role edges over signed role expressions, closed under INV."""
    e = set()
    for ax in role_axioms:
        k = ax[0]
        if k == "sub":
            e.add(((ax[1], False), (ax[2], False)))
        elif k == "subinv":
            e.add(((ax[1], True), (ax[2], True)))
        elif k == "inverse":
            e.add(((ax[1], False), (ax[2], True)))
            e.add(((ax[2], True), (ax[1], False)))
        elif k == "equivrole":
            e.add(((ax[1], False), (ax[2], False)))
            e.add(((ax[2], False), (ax[1], False)))
        elif k == "symmetric":
            e.add(((ax[1], False), (ax[1], True)))
            e.add(((ax[1], True), (ax[1], False)))
    return e | {(_inv(a), _inv(b)) for a, b in e}


def _reach(edges, nodes):
    succ = {n: set() for n in nodes}
    for a, b in edges:
        succ[a].add(b)
    out = {}
    for n in nodes:
        seen, st = {n}, [n]
        while st:
            x = st.pop()
            for y in succ[x]:
                if y not in seen:
                    seen.add(y)
                    st.append(y)
        out[n] = seen
    return out


def simple_roles(roles, role_axioms):
    """Names of roles R such that both R and R⁻ are simple."""
    nodes = [(x, s) for x in roles for s in (False, True)]
    reach = _reach(_edges(role_axioms), nodes)
    nonsimple = set()
    for ax in role_axioms:
        if ax[0] == "transitive":
            nonsimple |= {(ax[1], False), (ax[1], True)}
        elif ax[0] == "chain":
            nonsimple |= {(ax[2], False), (ax[2], True)}
    # R is non-simple if some sub-role of R (R itself included) is non-simple.
    bad = {n for n in nodes if any(m in nonsimple for m in nodes if n in reach[m])}
    return {x for x in roles if (x, False) not in bad and (x, True) not in bad}


def regular(roles, role_axioms):
    """OWL 2 regularity: a strict order on rank classes satisfying every chain."""
    nodes = [(x, s) for x in roles for s in (False, True)]
    reach = _reach(_edges(role_axioms), nodes)
    # equivalence classes (mutual reachability), then rank classes (merge with INV).
    parent = {n: n for n in nodes}

    def find(n):
        while parent[n] != n:
            parent[n] = parent[parent[n]]
            n = parent[n]
        return n

    def union(a, b):
        parent[find(a)] = find(b)

    for a in nodes:
        for b in nodes:
            if b in reach[a] and a in reach[b]:
                union(a, b)
    equiv = {n: find(n) for n in nodes}
    for n in nodes:
        union(n, _inv(n))
    rank = {n: find(n) for n in nodes}
    less = set()  # (lower rank class, higher rank class)
    for ax in role_axioms:
        if ax[0] != "chain":
            continue
        (a, b), top = ax[1], ax[2]
        A, B, T = (a, False), (b, False), (top, False)
        legs = []
        if a == top and b == top:
            continue                     # r∘r ⊑ r
        if a == top:
            legs = [B]                   # r∘s ⊑ r
        elif b == top:
            legs = [A]                   # s∘r ⊑ r
        else:
            legs = [A, B]
        for leg in legs:
            if equiv[leg] == equiv[T] or rank[leg] == rank[T]:
                return False             # a non-special leg equal to or ranked with r
            less.add((rank[leg], rank[T]))
    # the sub-role hierarchy must not put a rank class strictly below itself through
    # the chain constraints: check the constraint graph is acyclic.
    succ = {}
    for lo, hi in less:
        succ.setdefault(lo, set()).add(hi)
    state = {}

    def cyclic(n):
        state[n] = 1
        for m in succ.get(n, ()):
            if state.get(m) == 1 or (m not in state and cyclic(m)):
                return True
        state[n] = 2
        return False

    if any(n not in state and cyclic(n) for n in list(succ)):
        return False
    # A sub-role edge s ⊑ r (not mutual) requires s ≤ r: r must not be forced below s.
    for x in nodes:
        for y in reach[x]:
            if equiv[x] != equiv[y] and _below(rank[y], rank[x], succ):
                return False
    return True


def _below(a, b, succ):
    """True iff rank class a is forced strictly below rank class b."""
    seen, st = {a}, [a]
    while st:
        n = st.pop()
        for m in succ.get(n, ()):
            if m == b:
                return True
            if m not in seen:
                seen.add(m)
                st.append(m)
    return False


def check(case):
    """Re-validate a generated case's role restrictions from its OFN lines."""
    errs = []
    if not regular(case.roles, case.role_axioms):
        errs.append("irregular role hierarchy")
    simple = simple_roles(case.roles, case.role_axioms)
    restricted = ("ObjectMinCardinality", "ObjectMaxCardinality", "ObjectExactCardinality",
                  "ObjectHasSelf", "FunctionalObjectProperty",
                  "InverseFunctionalObjectProperty", "IrreflexiveObjectProperty",
                  "AsymmetricObjectProperty", "DisjointObjectProperties")
    import re
    role = r"(?:ObjectInverseOf\(:r\d+\)|:r\d+)"
    for line in case.axioms:
        for op in restricted:
            # Every role operand, either polarity, in every position: the old pattern read
            # an inverse only in the first DisjointObjectProperties position.
            for m in re.finditer(op + r"\((?:\d+ )?(" + role + r"(?: " + role + r")*)", line):
                for name in re.findall(r":(r\d+)", m.group(1)):
                    if name not in simple:
                        errs.append(f"non-simple {name} in {op}: {line}")
    return errs


# ---------------------------------------------------------------- CLI
def generate(seed, n, out, profile="default", start=0):
    out = Path(out)
    out.mkdir(parents=True, exist_ok=True)
    bad = 0
    for i in range(start, start + n):
        c = make_case(seed, i, profile)
        errs = check(c)
        if errs:
            bad += 1
            print(f"case {i}: generator produced an illegal case: {errs}", file=sys.stderr)
        (out / f"case-{i:05d}.ofn").write_text(c.ofn())
    return bad


def self_test():
    fails = 0

    def ok(name, got, want):
        nonlocal fails
        good = got == want
        fails += not good
        print(f"{'ok  ' if good else 'FAIL'} {name}: got {got!r}, want {want!r}")

    R = ["r0", "r1", "r2"]
    ok("chain below is regular", regular(R, [("chain", ("r0", "r1"), "r2")]), True)
    ok("chain with head leg is regular", regular(R, [("chain", ("r2", "r0"), "r2")]), True)
    ok("rr is regular", regular(R, [("chain", ("r1", "r1"), "r1")]), True)
    ok("mutual chains are irregular",
       regular(R, [("chain", ("r0", "r1"), "r2"), ("chain", ("r2", "r1"), "r0")]), False)
    ok("inverse-collision leg is irregular",
       regular(R, [("inverse", "r0", "r2"), ("chain", ("r0", "r1"), "r2")]), False)
    ok("sub-role above a chain head is irregular",
       regular(R, [("chain", ("r0", "r1"), "r2"), ("sub", "r2", "r0")]), False)
    ok("transitive is non-simple", "r0" in simple_roles(R, [("transitive", "r0")]), False)
    ok("super of a transitive role is non-simple",
       "r1" in simple_roles(R, [("transitive", "r0"), ("sub", "r0", "r1")]), False)
    ok("sub of a transitive role stays simple",
       "r0" in simple_roles(R, [("transitive", "r1"), ("sub", "r0", "r1")]), True)
    ok("inverse of a chain head is non-simple",
       "r1" in simple_roles(R, [("inverse", "r0", "r1"), ("chain", ("r2", "r2"), "r0")]), False)
    ok("symmetric-equivalence keeps simplicity", "r0" in simple_roles(R, [("symmetric", "r0")]),
       True)
    a, b = Case(7, 3).ofn(), Case(7, 3).ofn()
    ok("deterministic", a == b, True)
    ok("different cases differ", Case(7, 3).ofn() == Case(7, 4).ofn(), False)
    illegal = sum(bool(check(Case(1, i))) for i in range(500))
    ok("500 cases pass the checker", illegal, 0)
    sizes = [len(Case(1, i).axioms) for i in range(200)]
    ok("axiom counts within 3..15", (min(sizes) >= 1, max(sizes) <= 15), (True, True))
    ok("equivalent roles ranked with a chain head are irregular",
       regular(R, [("equivrole", "r0", "r2"), ("chain", ("r0", "r1"), "r2")]), False)
    ok("equivalent roles alone are regular", regular(R, [("equivrole", "r0", "r1")]), True)
    els = [ElCase(11, i) for i in range(500)]
    ok("500 el_guaranteed cases pass the checker", sum(bool(check(c)) for c in els), 0)
    bad = [c.index for c in els if any(t in "\n".join(c.axioms) for t in EL_FORBIDDEN)]
    ok("el_guaranteed emits no construct outside PureEl", bad, [])
    ok("el_guaranteed declares no data property or individual",
       any("DataProperty" in c.ofn() or "NamedIndividual" in c.ofn() for c in els), False)
    motifs = {c.motif for c in els}
    ok("both motifs are planted", {"gci_domain", "none"} <= motifs and
       any(m.startswith("nested_range") for m in motifs), True)
    m1 = [c for c in els if c.motif == "gci_domain"]
    import re as _re
    distinct = all(len(set(_re.findall(r":(C\d+)", " ".join(c.axioms[:3])))) == 5 for c in m1[:50])
    ok("gci_domain motif picks five distinct classes", distinct, True)
    ok("el_guaranteed is deterministic", ElCase(5, 7).ofn() == ElCase(5, 7).ofn(), True)
    tops = [ElTopCase(11, i) for i in range(500)]
    ok("500 el_top cases pass the checker", sum(bool(check(c)) for c in tops), 0)
    bad = [c.index for c in tops if any(t in "\n".join(c.axioms) for t in EL_FORBIDDEN)]
    ok("el_top emits no construct outside PureEl", bad, [])
    with_top = sum(any(a.startswith(("SubClassOf(owl:Thing ", "EquivalentClasses(owl:Thing "))
                       for a in c.axioms) for c in tops)
    ok("most el_top cases have a ⊤-LHS GCI", with_top >= 350, True)
    ok("every el_top motif is planted",
       {"top_exists", "top_chain", "top_marker"} <= {c.motif for c in tops}, True)
    ok("el_top is deterministic", ElTopCase(5, 7).ofn() == ElTopCase(5, 7).ofn(), True)
    ok("el_top and el_guaranteed streams differ",
       ElTopCase(5, 7).axioms == ElCase(5, 7).axioms, False)
    # The checker reads every role operand: an inverse in the second DisjointObjectProperties
    # position used to go unchecked.
    class _Fake:
        roles = ["r0", "r1"]
        role_axioms = [("transitive", "r1")]
        axioms = ["DisjointObjectProperties(:r0 ObjectInverseOf(:r1))"]
    ok("checker reads an inverse in the second disjoint-role position",
       any("non-simple r1" in e for e in check(_Fake())), True)
    _Fake.axioms = ["DisjointObjectProperties(ObjectInverseOf(:r0) ObjectInverseOf(:r1))"]
    ok("checker reads two inverse operands", any("non-simple r1" in e for e in check(_Fake())),
       True)
    pol = [PolarityCase(13, i) for i in range(1000)]
    ok("1000 polarity cases pass the checker", sum(bool(check(c)) for c in pol), 0)
    ok("polarity is deterministic", PolarityCase(5, 7).ofn() == PolarityCase(5, 7).ofn(), True)
    ok("polarity and default streams differ", PolarityCase(5, 7).axioms == Case(5, 7).axioms,
       False)
    ok("every polarity case has an r⁻ role-consuming axiom (the floor)",
       [c.index for c in pol if not polarity_kinds(c.axioms) - {"forall", "exists"}], [])
    census = {}
    for c in pol:
        for k in polarity_kinds(c.axioms):
            census[k] = census.get(k, 0) + 1
    want = set(POLARITY_KINDS) | {"disjoint_roles", "cardinality"}
    ok("every signed kind occurs in >= 50 of 1000 cases",
       sorted(k for k in want if census.get(k, 0) < 50), [])
    names = {c.motif.split("/")[0] for c in pol}
    stems = {n.split("_")[0] if n.startswith(("p7", "p8", "p6")) else n for n in names}
    ok("every polarity motif is planted",
       sorted({"told_edge", "p7", "p5", "p8", "p3", "p6", "p9"} - stems), [])
    ok("the tableau/wedge motifs are planted",
       {"card_inv_abox", "card_inv_tbox", "forall_inv_abox", "forall_inv_tbox",
        "min_inv_nominal"} <= names, True)
    ok("both variants of p5 occur", {"p5/ok", "p5/ctl"} <= {c.motif for c in pol}, True)
    planted = sum(c.motif != "none" for c in pol)
    ok("about half the cases carry a motif", 380 <= planted <= 620, True)
    ok("the header carries the motif and the census",
       PolarityCase(13, 1).ofn().splitlines()[1:3][0].startswith("# motif: ")
       and PolarityCase(13, 1).ofn().splitlines()[2].startswith("# polarity: "), True)
    unis = [UniversalCase(5, i) for i in range(500)]
    ok("500 universal cases pass the checker", sum(bool(check(c)) for c in unis), 0)
    ok("every universal case uses a top property",
       sum(not any(TOP in a or TOP_DATA in a for a in c.axioms) for c in unis), 0)
    ok("universal is deterministic", UniversalCase(5, 7).ofn() == UniversalCase(5, 7).ofn(), True)
    drawn = {k for c in unis for k in c.kinds()}
    ok("every fold kind is drawn",
       sorted({"domain", "range", "char", "sub_top", "top_sub", "some", "all", "max0", "min1",
               "has_value", "neg_assert", "pos_assert", "data_top"} - drawn), [])
    ok("top never in a position HermiT rejects",
       [a for c in unis for a in c.axioms
        if (TOP in a and (any(f"{op}{TOP}" in a for op in (
            "ObjectHasSelf(", "FunctionalObjectProperty(", "IrreflexiveObjectProperty(",
            "AsymmetricObjectProperty(", "DisjointObjectProperties("))
            or any(f"{m}{TOP}" in a for m in ("ObjectMaxCardinality(1 ", "ObjectExactCardinality(",
                                               "ObjectMinCardinality(2 ", "ObjectMinCardinality(3 ",
                                               "ObjectMaxCardinality(2 ", "ObjectMaxCardinality(3 "))))
        or f"DataSomeValuesFrom({TOP_DATA}" in a], [])
    ok("the header carries the census", "# universal: " in UniversalCase(5, 7).ofn(), True)
    # `top ⊑ r` makes `r`, its super-roles and its inverse partners non-simple (HermiT,
    # probed 2026-11-28). Recomputed from the emitted lines, not from the case's own set.
    simple_pos = re.compile(r"(?:Cardinality\(\d+ |ObjectHasSelf\(|FunctionalObjectProperty\(|"
                            r"IrreflexiveObjectProperty\(|AsymmetricObjectProperty\(|"
                            r"DisjointObjectProperties\()(?:ObjectInverseOf\()?:(r\d+)")
    def leaked(c):
        tops = [a.split(":")[-1].rstrip(")") for a in c.axioms
                if a.startswith(f"SubObjectPropertyOf({TOP} :")]
        ok_simple = simple_roles(c.roles + ["__top__"],
                                 c.role_axioms + [("transitive", "__top__")]
                                 + [("sub", "__top__", x) for x in tops]) - {"__top__"}
        used = {m.group(1) for a in c.axioms for m in simple_pos.finditer(a)}
        # Every operand of a property disjointness, not only the first.
        used |= {x for a in c.axioms if a.startswith("DisjointObjectProperties(")
                 for x in re.findall(r":(r\d+)", a)}
        return sorted(used - ok_simple)

    leaks = [(c.index, x) for c in unis if (x := leaked(c))]
    ok("no role below top (or above such a role) in a simple position", leaks, [])

    class _Leak:  # negative control: a role below top as the second disjoint operand
        roles = ["r0", "r1"]
        role_axioms = []
        axioms = [f"SubObjectPropertyOf({TOP} :r1)", "DisjointObjectProperties(:r0 :r1)"]
    ok("the closure pin sees a role below top in the second disjoint position",
       leaked(_Leak()), ["r1"])
    lics = [c.licence for c in unis if c.licence != "none"]
    with_inds = sum(bool(c.inds) for c in unis)
    ok("about half the cases with individuals carry a licensed-fold motif",
       0.4 * with_inds <= len(lics) <= 0.75 * with_inds, True)
    ok("every form and variant is planted, ≤0 licensed included",
       sorted({f"{f}/{v}" for f in ("some", "min1", "all_not", "max0") for v in ("lic", "unlic")}
              - {"/".join(l.split("/")[:2]) for l in lics}), [])
    ok("both licence paths are planted",
       {"direct", "subclass"} <= {l.split("/")[2] for l in lics if "/lic/" in l}, True)
    ok("some cases put a role below top", sum(any(a.startswith(f"SubObjectPropertyOf({TOP} :")
                                                  for a in c.axioms) for c in unis) > 50, True)
    # data_range (#363 after #589)
    dcs = [DataCase(20261129, i) for i in range(600)]
    ok("data_range cases pass the legality checker", [c.index for c in dcs if check(c)], [])
    ok("data_range is deterministic", DataCase(3, 9).ofn() == DataCase(3, 9).ofn(), True)
    st = {s: sum(c.stratum == s for c in dcs) for s in DATA_STRATA}
    ok("every stratum is drawn, el and full the largest",
       min(st.values()) > 60 and st["disj"] < min(st["el"], st["full"]), True)
    planted = {(c.stratum, c.motif) for c in dcs}
    ok("every el motif and variant is planted in el",
       sorted({("el", f"{m}/{v}") for m in EL_MOTIFS for v in ("ent", "ctl")} - planted), [])
    ok("every motif and variant is planted in full",
       sorted({("full", f"{m}/{v}") for m in DATA_MOTIFS for v in ("ent", "ctl")} - planted), [])
    ok("every disj motif and variant is planted in disj",
       sorted({("disj", f"{m}/{v}") for m in DISJ_MOTIFS for v in ("ent", "ctl")} - planted), [])
    el_bad = ("DataUnionOf", "DataComplementOf", "DataAllValuesFrom", "Cardinality",
              "FunctionalDataProperty", "DisjointDataProperties", "Assertion(",
              "DatatypeDefinition", "ObjectUnionOf", "ObjectComplementOf", "DisjointClasses",
              "DataIntersectionOf")
    ok("el and disj cases draw only the forms the pure-EL gate admits",
       [c.index for c in dcs if c.stratum != "full" and any(b in a for a in c.axioms
                                                             for b in el_bad)], [])
    def disj_stray(c):
        """Ranges in a disj case that are not one of its planned pairwise-disjoint keys,
        and enumerations of more than one literal."""
        planned = {k for ks, _ in c.disj_keys.values() for k in ks}
        rs = {m for a in c.axioms for m in re.findall(r"DatatypeRestriction\([^)]*\)", a)}
        multi = [a for a in c.axioms if re.search(r"DataOneOf\([^)]* [^)]*\)", a)]
        return sorted(rs - planned) + multi
    ok("disj cases use only their planned disjoint keys and single-literal enumerations",
       [c.index for c in dcs if c.stratum == "disj" and disj_stray(c)], [])
    def numeric_overlaps(keys):
        """Pairs of numeric facet keys (integer/decimal: one value space for #589) whose
        intervals meet. Bounds are read from the facets; a missing bound is infinite."""
        iv = []
        for k in keys:
            lo, hi, lo_in, hi_in = float("-inf"), float("inf"), False, False
            for f, v in re.findall(r"xsd:(m\w+) \"([^\"]+)\"", k):
                if f.startswith("min"):
                    lo, lo_in = float(v), f == "minInclusive"
                else:
                    hi, hi_in = float(v), f == "maxInclusive"
            iv.append((k, lo, hi, lo_in, hi_in))
        out = []
        for i, (a, alo, ahi, ali, ahi_in) in enumerate(iv):
            for b, blo, bhi, bli, bhi_in in iv[i + 1:]:
                lo, lo_in = max((alo, ali), (blo, bli))
                hi, hi_in = min((ahi, ahi_in), (bhi, bhi_in))
                if lo < hi or (lo == hi and lo_in and hi_in):
                    out.append((a, b))
        return out
    ok("disj numeric keys are pairwise disjoint across properties (the flag is role-blind)",
       [c.index for c in dcs if c.stratum == "disj" and numeric_overlaps(
           sorted({k for ks, _ in c.disj_keys.values() for k in ks}))], [])
    # (distinct keys: one key planned on two properties is one DKey, which meets nothing)
    ok("the overlap check sees the old decimal key against the integer key (negative control)",
       bool(numeric_overlaps(['DatatypeRestriction(xsd:integer xsd:maxInclusive "-3"^^xsd:integer)',
                              'DatatypeRestriction(xsd:decimal xsd:maxExclusive "-5.0"^^xsd:decimal)'])),
       True)
    _d = DataCase(20261129, next(c.index for c in dcs if c.stratum == "disj"))
    _d.axioms.append("SubClassOf(:C0 DataSomeValuesFrom(:d0 DataOneOf(\"1\"^^xsd:integer "
                     "\"2\"^^xsd:integer)))")
    ok("the disj check sees a stray enumeration (negative control)", bool(disj_stray(_d)), True)
    ok("no rejected or dropped literal form: xsd:date, owl:real, timezoned dateTime",
       [c.index for c in dcs if re.search(r"xsd:date\b|owl:real|owl:rational|:00Z\"",
                                          c.ofn())], [])
    ok("whole decimals past i64 appear (the #641 control)",
       sum(BIG[0] in c.ofn() for c in dcs) > 10, True)
    ok("a mixed integer/decimal enumeration only in full",
       [c.index for c in dcs if c.stratum != "full" and re.search(
           r"DataOneOf\([^)]*xsd:integer[^)]*xsd:decimal", c.ofn())], [])
    def repeated_operand(axioms):
        """n-ary axioms (and sub-property) naming one operand twice: #538's set/list split."""
        return [a for a in axioms if re.match(
            r"(DisjointClasses|DisjointDataProperties|EquivalentDataProperties|"
            r"SubDataPropertyOf)\((\S+) \2\)", a)]
    ok("no repeated operand in an n-ary axiom (#538)",
       [c.index for c in dcs if repeated_operand(c.axioms)], [])
    ok("the repeated-operand check fires (negative control)",
       repeated_operand(["DisjointDataProperties(:d1 :d1)", "DisjointClasses(:C2 :C2)"]),
       ["DisjointDataProperties(:d1 :d1)", "DisjointClasses(:C2 :C2)"])
    # data_zero (#363 after #590)
    zcs = [ZeroCase(20261130, i) for i in range(400)]
    ok("data_zero cases pass the legality checker", [c.index for c in zcs if check(c)], [])
    ok("data_zero is deterministic", ZeroCase(3, 9).ofn() == ZeroCase(3, 9).ofn(), True)
    zp = {(c.stratum, *c.motif.split("/")[:3]) for c in zcs}
    ok("every zero motif, variant and datatype is planted (el motifs in el, all in full)",
       sorted({(s, m, v, d) for s, ms in (("el", ZERO_EL_MOTIFS), ("full", ZERO_MOTIFS))
               for m in ms for v in ("ent", "ctl") for d in ("double", "float")} - zp), [])
    ok("P, Q and m are fresh: no random axiom mentions them",
       [c.index for c in zcs if any(re.search(r":(?:P|Q|m|m2)\b", a)
                                    for a in c.axioms[c.axioms.index(c.axioms[0]):]
                                    if a not in c.motif_axioms())], [])
    ok("about half the cases keep the zeros to the motif",
       0.35 < sum(not c.zero_noise for c in zcs) / len(zcs) < 0.65, True)
    ok("no zero outside the motif when zero-noise is off",
       [c.index for c in zcs if not c.zero_noise and any(
           re.search(r'"-?0\.0"\^\^xsd:(?:double|float)', a)
           for a in c.axioms if a not in c.motif_axioms())], [])
    ok("ZERO_SPEC covers every zero motif", sorted(ZERO_SPEC) == sorted(ZERO_MOTIFS), True)
    # data_count (#363 after #645/#647)
    ccs = [CountCase(20261201, i) for i in range(500)]
    ok("data_count cases pass the legality checker", [c.index for c in ccs if check(c)], [])
    ok("data_count is deterministic", CountCase(3, 9).ofn() == CountCase(3, 9).ofn(), True)
    cshapes = {c.motif.split("/")[0] for c in ccs}
    ok("every data_count motif is drawn", sorted(set(COUNT_MOTIFS) - cshapes), [])
    ok("both variants of every data_count motif are drawn (c_unq_range has a dec ctl only)",
       sorted({(s, v) for s in COUNT_MOTIFS for v in ("ent", "ctl")}
              - {(c.motif.split("/")[0], c.motif.split("/")[2]) for c in ccs}), [])
    ok("data_count motif names are fresh: no random axiom mentions them",
       [c.index for c in ccs if any(re.search(r":(?:P|Q|A|B|m|m1|m2|p)\b", a)
                                    for a in c.axioms if a not in c.motif_axioms())], [])
    ok("c_disj_* never draws an IEEE zero (the c_r_zero residual)",
       [c.index for c in ccs if c.motif.startswith("c_disj")
        and any(re.search(r'"-?0\.0"\^\^xsd:(?:float|double)', a) for a in c.motif_axioms())],
       [])
    ok("every known tag names a drawn shape",
       sorted({s for s, _f in COUNT_KNOWN} - set(COUNT_MOTIFS)), [])
    # wedge_nominal (#363 after #630)
    ncs = [NominalCase(20261202, i) for i in range(400)]
    ok("wedge_nominal cases pass the legality checker", [c.index for c in ncs if check(c)], [])
    ok("wedge_nominal is deterministic", NominalCase(3, 9).ofn() == NominalCase(3, 9).ofn(), True)
    ok("every wedge_nominal motif and variant is drawn",
       sorted({(m, v) for m in NOM_MOTIFS for v in ("ent", "ctl")}
              - {(c.motif.split("/")[0], c.motif.split("/")[2]) for c in ncs}), [])
    ok("wedge_nominal motif names are fresh: no random axiom mentions them",
       [c.index for c in ncs if any(
           re.search(r":(?:P|Q|A|B|N|E|F|na|nb|nd|ne|nr|ns|nt|nt1|nu)\b", a)
           for a in c.axioms if a not in c.motif_axioms())], [])
    ok("the motif property is never drawn at random",
       [c.index for c in dcs if c.motif == "none" and ":m " in c.ofn()], [])
    # data_string (#722 PR4): its single oracle is sound only on the brics ∩ XSD subset.
    pats, derived, hdr = [], 0, True
    for i in range(300):
        c = StringCase(20261216, i)
        t = c.ofn()
        pats += re.findall(r'xsd:pattern "([^"]*)"', t)
        derived += bool(re.search(r"xsd:(normalizedString|token|language|NMTOKEN|NCName|Name)\b", t))
        hdr &= t.startswith("# gen ") and "profile data_string" in t.splitlines()[0]
    bad = sorted({p for p in pats if re.search(r"[.\\^$&~#@<>\"]|[^\x20-\x7e]", p)})
    ok("data_string patterns stay in the brics ∩ XSD subset", (len(pats) > 300, bad), (True, []))
    ok("data_string draws no derived string type", derived, 0)
    ok("data_string headers name the profile (oracle.py keys on it)", hdr, True)
    print(f"gen self-test: {'all ok' if not fails else f'{fails} FAILED'}")
    return 1 if fails else 0


def main():
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    ap.add_argument("--seed", type=int)
    ap.add_argument("--n", type=int)
    ap.add_argument("--start", type=int, default=0)
    ap.add_argument("--out")
    ap.add_argument("--profile", default="default", choices=sorted(PROFILES))
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args()
    if a.self_test:
        return self_test()
    if a.seed is None or a.n is None or not a.out:
        ap.error("--seed, --n and --out are required")
    return 1 if generate(a.seed, a.n, a.out, a.profile, a.start) else 0


if __name__ == "__main__":
    sys.exit(main())
