# Generated-ontology oracle net (#363 step 3)

The net generates small, legal OWL 2 DL ontologies and runs rustdl on each. It flags any answer where rustdl contradicts something Konclude and HermiT **both** agree on. It is a local tool and does not run in CI. The results are in `docs/assurance/query-surface-ledger.md` ("Generated-ontology oracle net").

| file | role |
|---|---|
| `gen.py` | seeded generator: 11 families; legality (regularity, simplicity) by construction and re-checked. Profile `el_guaranteed` (#363 step 3a) is a separate generator that stays inside rustdl's pure-EL gate, so `completeness_guaranteed` holds and a missed entailment is a finding; it plants #114/#81-shaped motifs and records them as `# motif:`. Profile `el_top` (#444/#445) is `el_guaranteed` plus ⊤-LHS GCIs (`⊤ ⊑ X`, `⊤ ≡ X`), which `el_guaranteed` never emits, on its own RNG stream; its motifs `top_exists`, `top_chain` and `top_marker` each end in a scored pair |
| `oracle.py` | Konclude ∩ HermiT agreement oracle, cached by sha256 |
| `run.py` | runs three rustdl arms per case and scores them; `report`, `detect` (mutant vs control) |
| `shrink.py` | ddmin to a minimal reproducer of one finding, gated on peer agreement |
| `seeds.txt` | the committed seeds |
| `../owl_readers.py` | peer-output readers, shared with `cross-command-laws.py` |

## Run it

```sh
source ~/rustdl/env.sh                      # JAVA_HOME, ROBOT_JAR; Konclude at ~/.local/bin/konclude
W=~/rustdl/work-363-gen
python3 scripts/gen/run.py gen --seed 20261103 --n 2000 --cases $W/cases
python3 scripts/gen/run.py run --cases $W/cases --bin <pinned rustdl> --tag control \
    --out $W/out --oracle-cache $W/ocache --cores 92,93,94
python3 scripts/gen/run.py run ... --tag M8b --bin <mutant pin> --first 500
python3 scripts/gen/run.py detect --out $W/out --control control --mutant M8b --first 500
python3 scripts/gen/shrink.py --case $W/cases/case-00042.ofn --kind pair-FP \
    --witness 'http://gen.rustdl/o#C1|http://gen.rustdl/o#C3' --bin <pin> \
    --oracle-cache $W/ocache --out $W/shrunk/42
```

Self-tests: `gen.py --self-test`, `run.py --self-test`.

## How a case is bucketed

A case goes into the first bucket that applies:

1. **invalid**: HermiT rejects the input as illegal (non-simple role or irregular hierarchy), or the input declares no classes. This is a generator defect, and the case is never scored.
2. **peer-fail**: a peer timed out (60 s cap) or failed.
3. **peer-disagree**: both peers finished but disagree on consistency, unsat classes, Thing-equivalent classes or pairs. The case is kept, never scored. The report says which peer rustdl sides with. Where HermiT's answer strictly contains Konclude's, the case is also scored against HermiT in the separate `hermit_superset` tier (declared for `data_range`; see below).
4. **rustdl-fail**: a rustdl arm crashed or hit its 30 s cap.
5. **finding**: an FP of any kind (never budget-exempt), a pair or unsat MISSED with `completeness_guaranteed: true`, or a gated `consistent --json` miss.
6. **exposed**: only misses that rustdl itself declares possible (`completeness_guaranteed: false`, trusted Sat, refused clauses, a deadline, and on `consistent --json` `universal_role_ordinary` (#543) or `data_case_split_risk` (#589)), or a miss under `collapsed_operands` (#538: a set reading where the peers read a list).

   A consistency miss on classify's `consistent` field is the pre-check tier: it is reported, but it does not change the bucket (a case with only that is **clean**).
7. **clean**: none of the above.

Peer verdicts are read from output content, never from exit codes:
- Konclude exits 0 on junk. Its run counts only if the hierarchy mentions every declared class, and inconsistency is read from the hierarchy, not from the log.
- HermiT writes nothing on an inconsistent KB and logs `InconsistentOntologyException`. A clean run logs nothing.

## Role-polarity fuzz (profile `polarity`, `run.py run --realize`)

Built after #526–#528, three role-polarity bugs (an inverse role `r⁻` read as `r`) that this net could not see. The default profile draws role characteristics, disjoint roles and role assertions on named roles only, has no negative role assertion, draws `r⁻` in 15% of class expressions, makes the ABox optional, and has no instance or realize arm.

**The profile** (`gen.py`, `PolarityCase`, its own RNG stream):
- **Signed roles everywhere:** characteristics, disjoint roles, Domain/Range, positive and negative assertions, ≤n/≥n/∀/∃, with `r⁻` at 0.5. Every case has 3–5 individuals.
- **Planted motifs:** half the cases carry one motif (`# motif: <name>/<variant>`), shaped after #526, #527, #528, P3/P6/P9, `≤1 r⁻` against two predecessors, `∀r⁻` and `≥2 r⁻.{a, c}`. Each is a consistent variant (`ok`) or a control that changes the answer (`ctl`).
- **A floor:** every case has an `r⁻` in some role-consuming axiom.
- **A census:** `# polarity:` lists the kinds present.

**The realize arms** (`--realize`): `realize --json` and `realize --saturation-only --json`, besides the usual three.
- **The peers** classify an augmented copy with `N_x ≡ {x}` per individual (fresh names, a conservative extension), so `x : C` iff `N_x ⊑ C`.
- **rustdl** always runs on the original, because the nominals would switch its nominal gates on.
- **Agreement** is computed per projection: the original classes (the classify and consistent arms) and the `N_x` rows (the types). A disagreement on one projection does not unscore the other.
- **Scoring:** a type rustdl reports that both peers refute is a `type-FP` (or `satonly-type-FP`) finding. A missed type is exposed only. `realize` refusing a consistent KB is a `consistency-FP`.
- **Shrinking:** `shrink.py --realize` re-augments every subset.

**Note:** `Asymmetric(r⁻)` ≡ `Asymmetric(r)` (likewise Irreflexive), so the `p6` motifs check the `r⁻` spelling, not a polarity drop. `--sat` adds `sat` for every declared class (the per-query surface). A `sat` refusal of an inconsistent KB is a verdict; any other failure on an agreed-consistent case is a `rustdl-fail`.

**Mutants** (`mutants/M13.patch`, `mutants/M14.patch`): data, never applied in the tree, never built by CI. They are polarity faults planted where no audit read the code line by line:
- M13: `apply_max` counts `≤n r⁻` over `r`-successors;
- M14: the wedge's predecessor count drops `flip()`.

Each header gives its base. Build one with `git apply`, then `cargo build --release -p owl-dl-cli`, then revert; run it as a `detect` arm against a control built from the same base.

## Universal-role fuzz (profile `universal`)

Built after #624 (#543 part 2), which states the Direct-Semantics meaning of each foldable use of `owl:topObjectProperty` as built-in axioms: `∃u.X` / `≥1 u.X` with X non-empty → ⊤; `∀u.⊥`, `∀u.¬X`, `≤0 u.X` → ⊥; `Domain/Range(u, C)` → `⊤ ⊑ C`. Those are new positive derivations, and no other profile emits a top property.

**The profile** (`gen.py`, `UniversalCase`, its own RNG stream):
- **Top in every OWL 2 DL position:** `∃top`, `∀top`, `≤0 top`, `≥1 top`, `hasValue(top, a)`, Domain and Range of top, `Reflexive/Symmetric/Transitive(top)`, `r ⊑ top`, `top ⊑ r`, positive and negative top assertions, `∃top.C(a)`, and `d ⊑ topDataProperty`. `R()` returns top 30% of the time.
- **Legality as HermiT checks it** (measured one file per form): HermiT treats top as non-simple. So top never appears where a simple role is required, and `top ⊑ r` is drawn first, then `r` and every role above it leave the simple positions too.
- **Not covered:**
  - #624's folds of `Self(u)`, `Irreflexive/Asymmetric(u)`, `Disjoint(u, s)`, `≤1`/`=1` on top, and `topDataProperty` in a class expression. HermiT rejects all of these, so the peers never adjudicate them.
  - Legal but not drawn: top as a chain leg, `ObjectInverseOf(top)`, and `EquivalentObjectProperties` / `InverseObjectProperties` with top.
- **Licences:** half the cases have 2–4 individuals. In about half of those (#638 review), a **licensed-fold motif** is planted on a filler `X`, in one of the four conditional forms: `∃u.X ⊑ B`, `≥1 u.X ⊑ B`, `B ⊑ ∀u.¬X`, `B ⊑ ≤0 u.X`.
  - Variant `lic` asserts a told instance of `X`, either directly or through a told subclass (the licence path).
  - Variant `unlic` asserts an instance of an unrelated class only.
  - The `# licensed: <form>/<variant>/<path>` header line records which.
- **A floor and a census:** every case uses a top property; `# universal:` lists the kinds present.

**Scoring note:** `consistent --json`'s gate now also requires `universal_role_ordinary: false`. With it set, rustdl declares that a negative answer may be wrong, so a "consistent" on an inconsistent KB is exposed, not a finding. The first calibration batch flagged such a case (a non-folded `≤0 top.C`) as a finding before this change.

**Mutants** (`mutants/MU1.patch`, `MU2.patch`, `MU3.patch`), faults planted in `top_bottom_roles.rs`'s `FoldCtx`:
- MU1: every atomic class counts as non-empty, so the licence check is gone and `∃u.C` folds to ⊤ for any `C`;
- MU2: `∀u.X` folds to ⊥ for any filler, not only `⊥` or `¬X` with X non-empty;
- MU3: a class with no told instance is licensed by any other class's told instance, the licence taken from an unrelated class. The `unlic` motifs are what this one trips: 42 of its 49 detections in cases 0–499.

## Data-range fuzz (profile `data_range`, `run.py run --realize --sat`)

Built after #589 Step 1 (#639), which made every surface report `data_case_split_risk`: a data key that is not a single value meets another key of its space with no seeded `⊑` edge, so an answer may need reasoning by cases over values. The older profiles draw almost no data (integer `hasValue` 0–9 and integer ranges). Two goals:
- **False positives** in DKey seeding, range/enumeration containment, data counting and cross-type equality, scored at every tier.
- **The D10 shape**, declared before the run: a miss with `completeness_guaranteed: true`, `data_case_split_risk: false`, nothing dropped and not `incomplete` is a finding. The report's `certificate_conflicts` lists any certificate issued alongside the flag, a drop or a deadline. It should be empty.

**The profile** (`gen.py`, `DataCase`, its own RNG stream):
- **Value spaces:** integer (and `nonNegativeInteger`), decimal (including whole decimals past i64, #641's shape), double, float (with the adjacent pair 1.0 / 1.0000001), boolean, string, language-tagged and `rdf:PlainLiteral` literals, and timezone-free dateTime.
  - Values are drawn from a small colliding pool, so keys meet.
  - **Not drawn:** signed zero, NaN and INF (#640/#590); bare `rdf:langString`; `owl:real` / `owl:rational`; `xsd:date`; `HasKey`.
- **Legality as HermiT checks it, and certification as rustdl does,** were both measured one file per form on main d8229918:
  - HermiT rejects `xsd:date` and any `owl:real` literal.
  - rustdl drops (and so never certifies) a timezoned dateTime, a mixed-datatype `DataOneOf`, `DataIntersectionOf` of a type and an enumeration, `owl:real` / `owl:rational`, string facets and `DatatypeDefinition`.
- **Three strata** (`# data-stratum:`), so each tier is reachable:
  - **`el`:** forms rustdl certifies: ∃d.K for a bare type, a facet range or a one-datatype enumeration, `hasValue`, Domain, Range, sub/equivalent data properties.
  - **`disj`:** pairwise-disjoint keys and single points with lexical variants (`1` / `01` / `"1.0"^^decimal`, `"a"` / `"a@"^^rdf:PlainLiteral`), so the flag stays clear. This is where the certified, flag-clear tier lives.
  - **`full`:** adds ∀, data cardinalities, Functional, disjoint properties, unions, complements, `DatatypeDefinition`, class negation and union, and the ABox.
- **Motifs** (`# motif: <shape>/<ent|ctl>`, about half the cases) are planted on a fresh property `m` and fresh classes `P`, `Q`:
  - the #589 family: covers by points, subranges, integer sign and boolean values; Range narrowing a filler; an empty key;
  - integer against whole decimal, including past i64;
  - inclusive against exclusive bounds;
  - negative assertions on every member;
  - counting.

  `ctl` moves one piece. Both variants are scored by the oracle, never by the label. A dateTime `range_cover/ent` is **not** an entailment (the XSD 1.1 partial order; see the docstring).
- **No repeated operand** in an n-ary axiom. rustdl reads operands as a set (#538, `collapsed_operands`), the peers as a list. The scorer also exposes, rather than scores, a miss under `collapsed_operands`. The demotion is **case-wide and conservative**: it covers every certified miss in the case, including ones unrelated to the repeated axiom, and in every profile. It shows in `classify_exposed_miss_reasons` (first among the reasons), so it is never silent.

**Scoring additions** (`run.py`):
- **The `hermit_superset` tier**, declared before the control: Konclude under-reports data entailments (covers, counting, empty ranges). Where HermiT's answer strictly contains Konclude's, rustdl is also scored against HermiT.
  - These cases stay `peer-disagree` and are reported separately.
  - Every finding there is adjudicated by hand before it counts.
- **Report columns:** `tiers_by_stratum` (scored, certified, certified without split risk), `classify_exposed_miss_reasons`, `certificate_conflicts` and `hermit_superset`.
- **`detect` counts a promotion**: a miss the control exposes but the mutant certifies (MD1). Before, it compared (kind, witness) only and missed this. It also lists every detecting case, not only the 20-case sample.

**Mutants** (`mutants/MD1.patch` … `MD4.patch`, base d8229918; MD1 and MD4 rebased to bbbf05c9, #363):
- MD1: `data_case_split_risk` always false (certifies the #589 misses);
- MD2: `OrdRange::subset` and `FloatRange::subset` ignore bound openness (false DKey edges);
- MD3: `IntInterval::capacity` one too small (false unsat under counting);
- MD4: a whole decimal never equals an integer. At d8229918 the plant was `decimal_as_int` always `None`; rebased by #363 it sits in `whole_decimal`, which also reaches #641's `int_set_holds_decimal` and flips the split-risk "meets" arm from over-flagging to under-flagging (an MD4 miss can now be certified).

The MD table's figures in `docs/assurance/query-surface-ledger.md` predate the #363 rebase, which widened MD1 and MD4. Re-derived at 08cbe209 (#363 part 2a, same 500 cases and oracle cache, control at the same base): MD1 detects 19/500 (all finding; 15 pair and 13 unsat misses), and MD4 25/500 (20 finding, 5 exposed). MD4's gain is unsat/sat FPs (12, from 5), not certified misses: its exposed misses stay exposed.

## Signed-zero fuzz (profile `data_zero`, `run.py run --realize --sat`)

Built after #590 (#640), which made rustdl follow OWL 2 (Structural Specification §4.2): a literal value is read by **identity**, where `-0.0` and `0.0` are distinct, and a facet by **equality**, where `[0, 0]` holds both. **The peers depart from it**, and measured on one probe per motif (`ZERO_MOTIFS` × ent/ctl × float/double × zero sign; 64 files):
- HermiT reads `xsd:double` against the spec: a `{0.0, -0.0}` enumeration counts as one value, `Functional` with both zeros is consistent, and the `[0, 0]` cover is missed. On `xsd:float` it follows the spec.
- Konclude collapses the zeros: it derives `hasValue(-0) ⊑ hasValue(+0)`, and misses counting, `Functional` and the disjoint-property clash.

So two agreeing peers can be wrong, and this profile is scored by the spec.

**The profile** (`gen.py`, `ZeroCase`, its own RNG stream; `data_range` is byte-identical):
- **Pools:** double and float pools carry `-1.0, -0.0, 0.0, 1.0, 1.5`. In about half the cases (`# zero-noise: no`) the random part uses the plain pools, so the motif is the only zero source.
- **One zero motif per case** (`# motif: <shape>/<ent|ctl>/<float|double>/<zero>`) on a fresh property `m` (and `m2`) and fresh classes `P`, `Q`, which no random axiom mentions:
  - `z_points`: distinct points;
  - `z_facet`: a point against a facet with a zero bound;
  - `z_oneof_facet`: a one-member enumeration against a facet with a zero bound;
  - `z_cover`: the two points cover `[0, 0]`;
  - `z_func`: Functional with both zeros;
  - `z_count`: counting `{0, -0}` or `[0, 0]`;
  - `z_count_mixed`: `≥n d.[-1, 0] ⊓ ∀d.[0, 1]`;
  - `z_disjprop`: disjoint properties carrying one zero each.

  `ent` carries the spec consequence in `ZERO_SPEC`, and `ctl` does not. Facet bounds are drawn with either zero sign.

**The spec stream** (`run.py`: `score_spec`, `spec_owned`):
- **Scored whatever the peer verdict**, with one residual: on a `ctl` case where the peers disagree or fail, an inconsistency rustdl reports from the random part is judged only by rustdl's own motif-free recheck. If that recheck is wrong the same way, a false inconsistency there stays peer-disagree with no finding. Where the peers agree, the peer-scored consistency FP still catches it, since a `ctl` case's KB is never owned by the spec stream. Arms run even on peer-disagree and peer-fail cases.
- **Every arm that answers the consequence is judged:** classify and `--saturation-only` the consequence itself, `consistent` and `realize` inconsistency, `sat` P unsat. A `ctl` consequence rustdl derives is a `spec-FP`. When it comes from an inconsistent KB, it counts unless the case without its motif axioms is explicitly consistent: false (the recheck fails closed: a failed, timed-out or malformed recheck, or an absent field, counts the spec-FP; it is recorded).
- **A missed `ent` consequence** is a `spec-MISSED`: a finding only when certified (or under the `consistent --json` gate), and exposed otherwise. `--saturation-only` misses are not scored.
- **It replaces a peer-scored finding only on the same arm and the exact spec witness** (`P|Q`, `P` or `KB`), and only when both peers call the KB consistent. The KB is replaced only for an `ent` KB-level motif. `spec.overrode_peer_findings` lists where it did.
- **The inverse of #640's gate:** a case with a `-0` **value** or a `[0, 0]` facet that is certified is listed in `zero_certificate_conflicts`. A `-0` facet *bound* does not count, since facets compare by equality.

**Mutants** (`mutants/MZ*.patch`, base 460ebf70):
- MZ1: `PointMultiplicity` counts the zero point once.
- MZ2a: `key_subset` is sign-blind.
- MZ2b: `key_disjoint` is sign-blind. Its detections can only be exposed: every case it touches has a `-0`, so #640 withholds the guarantee.
- MZ3: the `DisjointDataProperties` literal keys collapse the sign.
- MZ5: `has_signed_zero_split` is always false. Declared criterion: a new `zero_certificate_conflicts` case, since every answer it certifies is right.

## Data-counting fuzz (profile `data_count`, `run.py run --realize --sat`)

Built after #645 (#647), which counts an unqualified `≥n d` against `d`'s filters and treats one value demanded on both members of a `DisjointDataProperties` pair as a clash. One motif per case (`gen.py`, `CountCase`, its own RNG stream), on fresh `P`, `Q`, `A`, `B` and `m`, `m1`, `m2`, `p`, none of which a random axiom mentions. The header is `# motif: <shape>/<form>/<ent|ctl>`:
- **Unqualified counts:** `c_unq_range`, `c_unq_neg` and `c_unq_abox` (`≥n m`, `¬≤k m`, `a : ≥n m` against a boolean, integer, string or float range).
- **Disjoint data properties:** `c_disj_shared`, `c_disj_range`, `c_disj_abox` and `c_disj_multi` (shared values; `{1,2}` on both members is the control).
- **Pigeonhole:** `c_pigeon` and `c_pigeon_exact`.
- **#647's documented residuals:** `c_r_intdec`, `c_r_ptenum`, `c_r_zero`, `c_r_lang`, `c_r_super` and `c_r_indirect`, with ABox forms of pigeon, lang and super.
- **Cross-datatype enumerations** (#650): `c_xdt`, five TBox forms plus an ABox form.
- **Qualified counts whose filler misses the range** (#651): `c_qdisj`, forms q1–q3.

`ent` carries `count_spec(shape, form)`, either P unsat or an inconsistent KB; `ctl` does not. Every label was checked on 125 probes, and HermiT agrees with all of them.

**Scoring** uses the spec stream from `data_zero`, generalised through `zero_motif`:
- **Never owns an FP:** HermiT follows the spec on counting, so a peer-scored FP is never owned in this profile.
- **Label conflicts:** `label_conflicts` lists cases where two agreeing peers, calling the KB consistent, contradict a label. It must be empty.
- **Known residuals** (`COUNT_KNOWN`) are scoped by (shape, form, arm). Only a miss on a documented arm is tagged `known: #NNN`: on the motif's own witness, or any miss of an inconsistency motif. A false positive never is. The tier is kept, so `detect` still sees a promotion.
  - A case with only known misses is bucketed `known`. A known miss promoted to certified stays in `known`, so compare `known.<tag>.certified_cases` (and `detect`), not the bucket. `run.py retag` recomputes tags and buckets from stored records.
  - Tags apply only to `ent` motifs: on an inconsistency motif every miss on a listed arm, and on a TBox motif only misses whose witness is made of motif classes.
  - The report gives, per tag: cases, certified cases, hits by arm and tier, and the certifiable denominator. Those counts are what a fix must drive to zero, and the tagged cases are its regression control.

**Mutants** (`mutants/MC*.patch`, base 0c57c710; MC2a and MC3a rebased to bbbf05c9, #363): MC1, MC2a/b, MC3a/b, MC4, MC5, MC6 and MC8. Their headers say what each breaks. MC2a/b and MC8 can only be detected as exposed misses: a disjoint pair sets `data_case_split_risk`, and MC8 makes classify trust the wedge.

## String-facet fuzz (profile `data_string`, `run.py run --realize --sat`)

Built for #722 PR4. Before it, no generated case used `xsd:pattern`, a length facet or a
string key in a count, so no random differential reached #728's keys, #733's derived types
or #737's per-node check.

**The oracle is HermiT alone** (`oracle.py`, `HERMIT_ONLY_PROFILES`; each record carries
`oracle_policy: hermit-only`). Konclude has no `xsd:pattern` support: measured 2026-12-16
on `A ⊑ ∃p.a+ ⊓ ∀p.b+` (not unsat), `∃p.a+ ⊑ ∃p.[ab]+` (not derived) and a length window
(not unsat), it reports none of them. An agreement oracle would discard every case, and a
peer that reads a pattern as plain `xsd:string` can derive false entailments. HermiT's
record is copied into the Konclude slot (`mirrored_from: hermit`), so agreement, projection
and types work unchanged. **A finding here has one oracle and is adjudicated by hand before
it counts.**

**Where HermiT and XSD could differ, nothing is drawn.** HermiT compiles a pattern with
brics, which reads `.` as any character (XSD: `[^\n\r]`), counts UTF-16 units (XSD: code
points), and treats `& ~ # @ < > "` as operators. So patterns use only literals and positive
classes over `{a, b, c}`, `* + ? {m} {m,n}`, `|` and groups (`STR_ATOMS`, `STR_QUANT`), and
values are ASCII. The derived types are not drawn (HermiT misses NMTOKEN ⊑ token and others,
#733).

**HermiT is never shown a `DataIntersectionOf`.** HermiT 1.4.5 inverts `≤n` / `=n` (and `¬≥n`)
over an intersection: `≤1 p.(a+ ∩ b+)`, an empty range, with the values `"a"` and `"b"` reads
inconsistent. It reads a `DatatypeDefinition` of the same range right. So for a single-oracle
profile `oracle.py` hands HermiT a copy with every intersection named
(`name_intersections`, exact in OWL 2; a record carries `intersections_named`, and a
single-oracle record without it is stale). The `run.py` self-test pins the rewrite. Found in
the #741 review; the controls are in `~/rustdl/sweeps/assurance/722/pr4/i742/hermit-ctl*.out`.
Register entry H1 in [`docs/assurance/oracle-defects.md`](../../docs/assurance/oracle-defects.md)
(Konclude's missing pattern support is K7).

**The profile** (`gen.py`, `StringCase`, its own RNG stream): every data property is a string
property. Keys are points, enumerations, `xsd:string`, patterns, length facets, a pattern
with a length facet, and (stratum `full`) intersections, unions and complements of them,
under ∃, ∀, Range, data cardinalities, Functional and the ABox. One motif per case on a
fresh `m`, `P`, `Q` (`# motif: <shape>/<form>/<ent|ctl>`):

| motif | `ent` | `ctl` |
|---|---|---|
| `s_sub` | `P ⊑ ∃m.K1`, `Q ≡ ∃m.K2`, `L(K1) ⊆ L(K2)`: `P ⊑ Q` | not a subset |
| `s_disj` | `P ⊑ ∃m.K1 ⊓ ∀m.K2`, disjoint: `P` unsat | overlapping |
| `s_count` | `≥n` over a key with fewer than `n` strings (qualified, or unqualified under ∀): `P` unsat | exactly `n` strings |
| `s_value` | `Q ⊑ hasValue(m, v)`, `P ≡ ∃m.K`, `v ∈ L(K)`: `Q ⊑ P` | `v ∉ L(K)` |
| `s_empty_inter` | an empty `DataIntersectionOf` under ∀, Range, `≥1`, `=1`, `≤0` (#722 PR4 item 4) | non-empty |
| `s_triple` | three keys that meet pairwise, not together (∀, or Functional with three ∃): `P` unsat | the third key widened |
| `s_union_all` | `∀m.(a+ ∪ b+)` (or Range) against `∃m.c+`: `P` unsat. rustdl drops the union (a signalled miss) | `∃m.[ac]+` |
| `s_len_window` | `∃m.(minLength 2) ⊓ ∀m.[ab]{0,1}`: `P` unsat | `[ab]{0,2}` |
| `s_abox` | `x` has `"ab"` against `∀m.a+`, or `"a"`, `"b"` against `≤1 m.[ab]+`: inconsistent | `[ab]+`, `≤2` |

The labels are hints; the oracle scores both variants.

## Wedge-nominal fuzz (profile `wedge_nominal`, `run.py run --realize --sat --order`)

Built after #630 (49f7a703), which fires nominal-target generators first in the wedge, behind `RUSTDL_WEDGE_NOMINAL_GEN_FIRST` (default 1). Each case gets one motif (`gen.py`, `NominalCase`), on fresh classes `P Q A B N E F`, roles `nr ns nt nt1 nu` and individuals `na nb nd ne`. The header is `# motif: n_<shape>/<form>/<ent|ctl>`. The shapes are n_rcycle, n_cascade, n_name, n_atleast, n_range, n_merge and n_extra. `nom_spec` gives an inconsistent KB, `P ⊑ Q` (n_extra) or P unsat. HermiT agrees with all 32 probe labels.

**Order law** (`--order`): classify, consistent, realize and sat also run under `GEN_FIRST=0`, and classify runs twice under `=1` (A/A).
- Only definite answers are compared: status ok, not `incomplete`, not `consistency_undetermined`.
- A one-sided item the oracle refutes is an `order-FP`, a finding. One it confirms is an `order-MISSED`: a finding if the missing side is certified with no trusted Sat, exposed otherwise. Without an agreed oracle it is a lead. A/A differences are the noise floor.
- An inconsistent side, an unsat subject and a ⊤-equivalent target all imply the other side's pairs. Those pairs are not one-sided, but an elided pair the oracle refutes is still an `order-FP` of its own side.
- "Certified" uses the same gates as `score`:
  - classify: `completeness_guaranteed`, no trusted Sat, no collapsed operands;
  - consistent: no trusted consistency, `dropped`, refused clauses, split risk, ordinary universal role or collapsed operands.
- **On the sat arms**, a definite answer is `sat`, `unsat` or `inconsistent`. A timeout or crash on either order makes the case `rustdl-fail`.
- **Realize** types on an individual the types oracle doesn't cover are leads.

**Spec scoring.** `n_` motifs are spec-scored through `zero_motif`, as in `data_zero`, so a peer-scored finding on P or KB is not owned. This is safe for `ent`, because entailment is monotone. A `ctl` label can be falsified by the random body, for example through a singleton domain, which would show up as a spec-FP to adjudicate; the 2026-12-02 control had none.

**Round 2026-12-02** (seed 20261202, gen `b06357a374b2`, N=400, binary 49f7a703):
- **Control:** 0 findings and 0 certificate conflicts. Order law: 0 findings, 0 leads, 0 A/A differences.
- **Buckets:** clean 354, peer-disagree 42, peer-fail 3 (Konclude timeouts), rustdl-fail 1.
- **The one rustdl-fail:** realize under `=0`, the pre-#630 order, on an n_rcycle ABox ctl. It takes 34.6 CPU-s, against 0.08 under the default; it terminates.
- **The 42 disagreements**, all adjudicated by hand: HermiT is right in all 42 and rustdl agrees with HermiT.
  - Konclude misses 36 planted n_cascade/n_merge consequences.
  - Konclude also misses Self with an asymmetric role (2 cases) and the ⊤-equivalences of r2 = r0⁻ with r0 symmetric (1 case).
  - In 1 case, Konclude calls an irreflexive self-loop KB consistent.
- **Partial coverage:**
  - realize/sat under `=0` and perquery ran on subsets only: perquery `=1` on cases 0–299 and `=0` on cases 0–59. Both have 0 law violations.
  - Mutants ran on cases 0–299, with `--order` for MN0 only.
  - **The `=0` sat arm was not fully checked in this round.** The `run.py` used then had two gaps:
    - a hang or crash on `sat_gf0` was invisible;
    - a one-sided `inconsistent` on the sat arms wasn't compared.

    Both are fixed since the review. A capped call costs at least 30 s, so the 31 cases over 15 CPU-s were re-run under `=0`: no timeout and no crash, and 0 FP and 0 missed unsat on the 27 with an agreed oracle. A crash on the other 369 cases, and a one-sided `inconsistent`, are not excluded.
- **#664/#667/#669:** main a8a7bc40 includes the fixes for all three issues (#672, #673, #670), which share an `InverseFunctional` role. 198 of the 500 bodies contain one. Those 198 were re-run on main with `--realize --sat`.
  - **Cases 0–399:** 154 of the 155 that have a control record are identical to 49f7a703, in findings, bucket and `consistent` on every arm. Case 261 differs only because its `rustdl-fail` came from the `=0` arm, which this run didn't have. None of the three defects changed an answer here, so the round's cases don't exercise them.
  - **Cases 400–499** have no control record: 37 clean and 6 peer-disagree. HermiT is right in all 6 and rustdl agrees with it:
    - 416, 435 and 499 are planted n_cascade P unsat, missed by Konclude;
    - in 419, 432 and 473 Konclude calls an inconsistent KB consistent:
      - 419 is an n_merge ABox motif;
      - in 432, `Reflexive(r1)` with `Domain(r1) ⊑ C8` makes everything `C3 ⊓ ¬C4`, so `r0(a0, a0)` puts a0 in C6, and `C3 ⊓ C6 ⊑ ⊥`;
      - in 473, `r0(a0, a0)` meets `Asymmetric(r0)`.

**Mutants** (`mutants/MN*.patch`, base 49f7a703; MN4 rebased to bbbf05c9, #363), detecting cases out of 300:

| mutant | detected | how |
|---|---|---|
| MN0: first-queue pushes dropped | 67 | exposed, flagged by `trusted_sat_refutations` / `relies_on_trusted_consistency`. The order law charges 90 rows to the default side and 0 to `=0`. |
| MN1: ordinary queue drained first | 0 | no answer changes. The declared telemetry criterion holds: 23 cases newly report `consistency_wedge_stalled` or churn stops. |
| MN2: NN rule merges any nominal holder | 42 | finding |
| MN3: at-least `neq` pairs never pushed | 33 | exposed. The first, nominal-qualifier-only version was masked. |
| MN4: `nn_possible` forced false | 18 | exposed |

## Stop rule

A finding on unmutated main stops at a minimised reproducer that both peers adjudicate. It then goes to the manager as an issue draft. Nothing is fixed inside this package.
