# Tableau pair-blocking outside the #664 regime

**Status: per-pair surfaces fixed by default when the encoding applies; classify residual open
(#661).** Scope of #664 step A. The chain half is fixed by two flags (#671 PR 4), both on by
default: the encoding since #671 PR 5, and the regime lift since #674. See "Behind the #671
flags" below for what still runs the historical gate, and for `classify`'s residual.

#664 made the main tableau's pair-blocking read the parent edge the way the blocked node's
unravelled copy would: parents equal on `Rel(E)`, equal edge-role sets, indirect blocking,
no suspended blocker, generate-last. That condition is only used in the **blocking regime**:
the ontology has some inverse reading and no role chain (`regime.rs`). A
`TransitiveObjectProperty` is lowered to the chain `r∘r ⊑ r`, so it leaves the regime too.

Outside the regime the historical subset condition runs (with edge-role-set equality when
inverses are read). With a role chain no parent condition is enough: a chain carries a
requirement past the parent (`late1`, #671). So the #664 shapes still read an unsat class
satisfiable once the ontology also declares an unrelated chain or transitive role (with
`RUSTDL_NONSIMPLE_REGIME=0`, or where the encoding does not apply; at the defaults all four rows
read `unsat`, see "Behind the #671 flags"):

| input | `sat Q` | HermiT |
|---|---|---|
| `par1` | `unsat` | unsat |
| `par1` + `TransitiveObjectProperty(:tt)` (`tt` unused) | **`sat`** | unsat |
| `inv1` + the same axiom | **`sat`** | unsat |
| `nc1` + the same axiom (a directly blocked node holds a nominal's only `∃` witness edge) | **`sat`** (main too) | unsat |

In the regime a nominal's `∃`/`≥` does not count a blocked neighbour as its witness unless the
nominal is that neighbour's tree parent (the SHOIQ safe-neighbour condition; `nc1`, `ne2`, `nkm3`,
`na2`, Fable's reviews of #672). Outside the regime the rule is off, so `nc1`'s shape keeps main's
wrong `sat` (`sat` blocks anywhere on main too). `ne2`'s and `nkm3`'s need a suspended node, and
nothing is suspended outside the regime.

Before #712 no field reported it: the answer came with `incomplete: false`, nothing dropped,
and the per-pair surfaces said nothing. Since #712, a main-tableau `Sat` that rested on any
pair block in a context whose role chains (a transitive role included) the encoding does not
cover is counted in `unencoded_chain_block_sats`; the `par1` and `inv1` rows above, run with
the encoding off, read `sat` with it at 1. In an encoded context nothing is counted (#674's
residual). `classify` trusts the wedge's `Sat` on these shapes (#661), so it withholds
`completeness_guaranteed` there.

`RUSTDL_BLOCKING_REGIME_REPORT=1` prints `blocking-regime: chains=… inverse_reading=…
regime=…` once per prepared ontology; `chains=true inverse_reading=true` marks an exposed
ontology.

## Behind the #671 flags

The encoding is on by default since #671 PR 5 (`RUSTDL_NONSIMPLE_ENCODE=0` turns it off), and
so is the regime lift since #674 (`RUSTDL_NONSIMPLE_REGIME=0` turns it off). With both, the
tableau prepares from the
automaton encoding (every `∀` over a non-simple role is a run of state classes, so no
requirement travels along a chain edge), suppresses chain edges between tree nodes, and the
regime admits chains. All four rows above then read `unsat`, as HermiT does, and `late1`'s
`PM` is found with the encoding alone too, so at default flags. The report line gains
`encoded=true lift=…`.

The following cases can still use unencoded blocking. The chain-prefix check below covers some of them.

- the analysis falls back (`rustdl nonsimple-report` prints `encodable=` other than `yes`: the
  state cap, a non-regular RBox, a decomposed chain it cannot read back, or `out_of_profile`: a
  non-simple role in a cardinality restriction other than `≥ 1`, functional and inverse
  functional included, in `ObjectHasSelf`, `DisjointObjectProperties`, asymmetry or
  irreflexivity). The state cap has three triggers (`crates/owl-dl-core/src/nonsimple.rs`):
  one role's ε-free automaton over `RUSTDL_NONSIMPLE_MAX_ROLE_STATES` (default 128), all of
  them over `RUSTDL_NONSIMPLE_MAX_STATES` (default 4,096, both signs of an inverse pair
  counted), or the ε-NFA built on the way over its hard bound, 16 × the per-role cap and at
  least 1,024 (2,048 at the defaults);
- the analysis succeeds but the encoding would add more than `RUSTDL_NONSIMPLE_MAX_AXIOMS`
  (default 250,000) axioms (`output_cap`; the output is states × fillers). **`nonsimple-report`
  still prints `encodable=yes` here**: it reports the analysis, and the output cap is decided
  later, when the encoding is built. Only `RUSTDL_TRACE=1` on the command that reasons shows it,
  as `wedge: nonsimple encoding Fallback(OutputCap)` (`oc_lp3`, below);
- a query interns a `∀` or `≤` over a non-simple role after preparation (a "late unencoded
  reader", e.g. `property_values` for a role with no probe family): that query runs unencoded
  and `RUSTDL_TRACE=1` prints `tableau: late unencoded reader, this query runs unencoded (#671)`.

### Unencoded role chains (#712)

In those unencoded contexts, with inverses read, edge-role-set equality alone never blocked a
fresh node once chains were present: the chain rule puts the chains' `sup` roles on an expanded
node's parent edge (`ro`: a fresh node's edge `{r363}`, every blocker's
`{r99, r363, r365, r99⁻, r365⁻}`), and `ro`'s per-query `sat` ran to its deadline.

**What runs now.** A main-tableau query in such a context tries strict edge comparison first,
under `RUSTDL_UNENCODED_CHAIN_STRICT_MS` (default 2,000). If it decides, that is the answer.
Only if it gives up (the budget, the node cap or the depth cap, with the caller's own deadline
still open) does a fresh context rerun it with a relaxed comparison on the chains' `sup` roles
(`TableauContext::edges_block`):

- simple roles must be equal (`ml2t` with the encoding off stays `unsat`);
- every `sup` role on the blocked node's edge must also be on the blocker's (`lp1`: a chain can
  put one there from the parent's side, `a⁻∘a ⊑ q`, `q∘r ⊑ s`);
- the blocker must carry no `∃R.D` or `≥n R.D` that a `sup` role only its edge has could
  serve, read from the blocker towards its parent (`lp2`, `lp4`: the parent witnesses it
  through that edge, and the blocked node's copy has none).

**What is guaranteed:** main's answer whenever the strict run decides within the budget;
otherwise a counted `Sat`. The rerun's three conditions close the shapes found in Fable's
reviews of #714 (each version before them was wrong on one) and are not a proof. A known hole
(Fable's final look, H1, `cap_lp9_12`): the guard looks only at the blocker's own `∃` served
from its parent, so an `∃v.W` on the blocker witnessed by a non-parent node through a chain that
starts on the extra `sup` edge (`s⁻∘c ⊑ v`) is not seen. Behind enough disjunction that the
strict run gives up, `Q` reads `sat` where `HermiT` says unsat (main runs to its deadline); the
`Sat` is counted and noted. Pinned as a known miss with the encoding off in
`tableau_parent_eq_cli.rs`; at the defaults the per-query surfaces now encode it and answer
right (#674, below). On input
outside OWL 2 DL (#692's `nonsimple_out_of_profile` > 0, `ml2t_sup`), where a merge can put a
`sup` role on an edge, there is no rerun: main's rule only, hang included.

A `classify` pair budget (200 ms by default) is shorter than the strict run's, so a pair there
ends with the strict run, as on main: the rerun helps per-query surfaces and deadline-free
paths (`sat-expr`, `subclass-expr`, `consistent` with the consistency wedge off).

**The signal.** Any main-tableau `Sat` that rested on a pair block in a context with unencoded
role chains is counted in `unencoded_chain_block_sats` (JSON of `classify`, `consistent`,
`realize`, `sat-expr`, `subclass-expr`; a stderr note on every command; Python
`rustdl.unencoded_chain_block_sats()`; a signal in the soundness net), whether the block came
from the strict run or the rerun, and `consistent` keeps `relies_on_trusted_consistency` on it.
That also covers misses main already had there: `cap_lp3` (`a∘r ⊑ t`, `t∘r ⊑ t2` under
`∀t2.D`, fully equal edges, no inverse; the `late1` class, under #674) and `lp2`'s `P` with the
encoding off read `sat` where `HermiT` says unsat, now counted. In such a context, a count of 0
means no `Sat` used a block. Pinned in `crates/owl-dl-cli/tests/tableau_parent_eq_cli.rs`
(`uc1`, `uc1a`, `ml2t`, `ml2t_sup`, `lp1`, `lp2`, `lp4` and their `cap_`/control variants,
`cap_lp3`).

### Chain prefixes when encoding falls back (#674)

For `a ∘ r ⊑ t` and `t ∘ r ⊑ t2`, a node can have an incoming `t` from
above its parent. Reusing an earlier node without that incoming edge can skip
the next `r` edge. Then the source's `∀t2.D` never reaches a successor
labelled `Z`, hiding the clash with `DisjointClasses(:Z :D)`.

The main tableau starts from universal and maximum restrictions and role
rules in the prepared ontology and query. It follows signed subroles and
both legs of contributing chains backwards, including intermediate chains
whose results only feed another chain. For each such chain it checks the
first leg and its mirror before accepting a pair block. Unread chains can
otherwise force factorial expansion under ancestor blocking (the `fan8_rd`
case in #815). When every chain is read and the answer is satisfiable, that
growth remains: in the #815 delta review a `readsat_8` fan (all eight chains
read, no clash) hit the live-node cap at about 3.8 CPU-s and 500 MB and
returned no verdict. The cut is signalled, not a wrong answer.

The nested guard also increases the cost of satisfiable fans when every
chain feeds a reader. The #823 review measured the following CPU seconds
for Q at state cap 1 against 01843433. Files are in `review-823/fan/`
on the `fixtures/codex-823` branch. The tri cases use default blocking.
The rn case disables anywhere blocking and the hypertableau.

| Input | Base | Nested guard |
|---|---:|---:|
| `tri6_all` | 0.02 | 1.00 |
| `tri8_all` | 0.04 | 5.5 |
| `tri12_all` | 0.04 | no answer within 60 s |
| `rn8_all` | 0.02 (sat) | 6.7 (unknown at the node cap, 496 MB) |

An incoming role present only at the proposed
blocked node rules out that blocker. Both ancestor and anywhere searches
use the check, including when there are no inverse restrictions.

On an irregular hierarchy the reasoner still checks materialised prefixes
at the node. It avoids materialised ancestor checks because in `g055min`
an inverse pair lets each new child renew the mismatch indefinitely.

For a nested prefix supplied by a two-edge chain, the irregular fallback
also checks the two **generating roles** leading into the parent (for a
tail of at least two edges) or grandparent (at least three). It considers
both orientations of chains feeding a universal or maximum. A match on
the blocked side alone rules out that blocker. Expanding a child cannot
change the roles that created its ancestors. This bounded check misses
paths supplied only by other edges, so the #712 warning still applies.

In `n5823117` five consecutive `r2` steps from C2 suffice. The first
two supply `r3` and hence `r4`. The next three supply `r5`, so `r6`
reaches a C3 witness required to be C4, disjoint with C3. C3 and C4 in
turn require C2. Both `sat` and default `classify` now find all three
empty classes. HermiT confirms them even with the inverse axiom
removed, making the role hierarchy regular.

On encoding fallback, the classification wedge also protects a bounded
set of prefixes. For a binary chain feeding a universal or maximum
through the signed role hierarchy, both legs must themselves have binary
chain producers. The wedge checks the first leg’s two generating roles
at the node, parent and grandparent, including mirrored chains. It refuses
a blocker missing such a prefix. It never asserts a clash from a mismatch.
Longer chains and paths formed only by inferred edges can still escape.

For regular nested chains the same one-sided comparison applies to the parents
when the remaining leg can span two edges, and to the grandparents when
it can span three. In `c08c_midnest`, the derived `u` edge ends at Y, the
parent of W, before the two-edge suffix `v`. In `c08_rnest`, the `a` edge
ends at P, the grandparent of W, before the three-edge suffix `v`.
Both now match HermiT at the defaults and at
`RUSTDL_NONSIMPLE_MAX_STATES=1`. The CLI tests also check the satisfiable
controls without disjointness.

A non-recursive suffix of four or more edges can still escape the
comparison. At cap 1, `n02_tail4_right` returns sat with #712 for P and Q.
Both are unsatisfiable, as the default encoding confirms. The CLI test
`four_edge_tail_miss_is_signalled_at_the_state_cap` pins both outcomes.

At each of these three depths the context keeps at most two signed roles
per reader-reachable chain. The check scans live incident edges and only
refuses reuse. It adds no labels or clashes and changes no encoding
budget. A refusal can make the search expand more nodes.

Both `RUSTDL_NONSIMPLE_ENCODE=0` and `RUSTDL_NONSIMPLE_STATE_CAP_RETRY=0`
disable this check. It runs only on unencoded input and skips
pure transitivity rules and the separate late-reader path.

On regular hierarchies the node check also compares the obligations of
live prefix sources. For `t ∘ r ⊑ t2`, two incoming `t` edges can have
different sources. If one source carries `∀t2.D`, the next `r` successor
must be D. Reusing a blocker whose sources lack that restriction can
skip the clash. The same applies to a maximum cardinality and to a
universal absorbed into a guarded role rule.

For each such label on a source of the proposed blocked node, some
source of the blocker on the same signed prefix must have that label.
This includes the mirrored chain. In `c09_diffsrc` the guard is X.
In `c12_sibling` the sibling acquires guard E through the g chain.
In `c11_trans_prefix` a transitive role supplies the prefix of a proper
chain. All three now match HermiT at the defaults and at state cap 1.

This test covers direct readers of the chain head at the node only.
It does not compare the identity or number of sources, or require a
single source to carry all matching labels. Parent and grandparent
checks still compare role presence only. A surviving block still carries
the #712 signal. The separate classification
wedge can still miss P and Q (#661).

`tableau_parent_eq_cli.rs::the_retry_fallbacks_match_hermit` checks both
fallbacks at the defaults, including the satisfiable Z control.

| fixture | fallback | `sat-expr` `P`, `Q` | `X` | `classify` | `HermiT` |
|---|---|---|---|---|---|
| `sc_lp3` (`lp3` plus 400 transitive sub-roles of `t2` and 400 `X ⊑ ∀t2.D_k`) | the state cap, after the retry (`state_cap=true … retry=minimised`) | unsat | unsat | `[X]`, `trusted_sat_refutations: 404` | P, Q, X unsat |
| `oc_lp3` (`lp3` plus 100 transitive sub-roles of `t2` and 2,600 `X ⊑ ∀t2.D_k`) | `output_cap` (`nonsimple-report`: `encodable=yes`) | unsat | unsat | `[X]`, `trusted_sat_refutations: 2,604` | P, Q, X unsat |

With `RUSTDL_NONSIMPLE_MAX_ROLE_STATES=500`, `sc_lp3`'s analysis succeeds
(`max_role_states=405 … encodable=yes`) and the encoding falls back on `output_cap` instead.

**Signals for remaining unencoded blocks**
- `sat-expr`, `subclass-expr`: `unencoded_chain_block_sats ≥ 1` and `completeness_guaranteed:
  false` in `--json`, and the #712 stderr note.
- `sat`, `subclass`, `explain`: these have no `--json`, so the #712 stderr note is their only
  signal.
- Python `is_class_satisfiable` and `is_subclass_of` (and the 22 other per-query functions,
  listed in `crates/owl-dl-py/tests/python/test_unencoded_chain_blocks.py`):
  a `CompletenessNotGuaranteedWarning` naming #712 since #674 (a per-call delta of the process-wide
  `rustdl.unencoded_chain_block_sats()` counter). Before, only the counter rose.
- Library: `QueryStats::unencoded_chain_block_sats` (from the `_with_stats` functions),
  `ProveFlags::unencoded_chain_block_sats` (`prove_entailment_rcstr_reporting`),
  `CeVerdict::unencoded_chain_block_sats`, `CeInstances::unencoded_chain_block_sats` and
  `InstanceFlags::unencoded_chain_block_sats` (from the instance `_reporting` functions), per
  call since #674. A function without a stats or flags result (`is_class_satisfiable`,
  `instances_of`, `realize`) has only the global counter.
- `prove --json`: `unencoded_chain_block_sats` since #674 (the process-global count).
- `instances-expr --json`: `unencoded_chain_block_sats` since #791 (the per-call
  `CeInstances` count).
- `classify`: `unencoded_chain_block_sats: 0` (the wedge's trusted `Sat` answers first), so
  only `completeness_guaranteed: false` and `trusted_sat_refutations > 0`. `diagnose` and
  `report` carry the same two since #752, as a stderr warning, a `# completeness:` header line
  and an HTML banner.
**Real files.** In the 1,920-file ORE pool, `ore_ont_1194`, `2738` and `2874` fall back on
`output_cap` on every surface; the retry does not rescue them (#719's digest pass). None is known
to give a counted wrong `Sat`: `classify` times out at 150 s on all three (no answer), and
`consistent` decides `2738` and `2874` at the defaults (`consistent: true`, not trusted,
`unencoded_chain_block_sats: 0`; 56 and 61 CPU-s, 2026-12-19). With the cap lifted
(`RUSTDL_NONSIMPLE_MAX_AXIOMS=20000000`) the encoding of `2738` adds 770,730 axioms and that of
`2874` 1,026,452 (3–4× the cap), and `consistent` then times out at 150 s on `2738` (the #674
scoping review's traced runs timed out too on `2874`, and on `1194` before its encoding was
reported). So extending the retry to `output_cap` and to the minimised
per-role cap (#674's option O1) is not funded: on `2738` it turns an answered `consistent`
into a timeout, and its only known gain is the constructed fixtures above.

### State-cap fallbacks on the per-query surfaces (#674)

Where main's analysis falls back on the state cap, the CLI's `sat`, `subclass`, `explain`,
`sat-expr`, `subclass-expr`, `consistent`, `prove`, `instance`, `instances` and
`instances-expr`, and Python's `is_consistent`, `is_class_satisfiable`, `is_subclass_of`,
`is_instance_of`, `instances_of`, `class_expression_satisfiable`,
`class_expression_entailed_subclass` and `class_expression_instances` (with their `_result`
forms), retry it
(`owl_dl_core::nonsimple::per_query_scope`):
- each component's automaton is minimised as it is built, before anything copies it (the
  ε-free automaton or its minimal DFA, whichever is smaller; same language);
- only the components the encoding reads count toward the caps.

On `ro`, the plain automata reach 107,607 states, 13,817 in the largest role; minimised they
are 1,076, 73 in the largest. In the 1,920-file ORE pool the six files main sends to the
state cap all encode this way: `ore_ont_1066`, `11196`, `11553`, `15695`, `3794`, `7646`.

So on those surfaces the `late1` class reads unsat, uncounted, where it read a counted `sat`:
`cap_lp3`, `cap_lp3_hier` (a 130-role transitive chain under `t`, cured only by minimising),
and `cap_lp9_12`'s `Q`, the #712 guard hole above. The hole itself is unchanged with the
encoding off.

The scope is held by the CLI's per-query commands above, by `property-hierarchy`, and, around
their consistency decision, by the reasoner's property-hierarchy functions (#736) and its
property disjointness and materialization functions (#739: the property half of `disjoint` and
`realize --properties`); see `owl_dl_core::nonsimple::per_query_scope`.
The scope is not taken by `classify`, `realize`, Python's other
functions, or library callers. Their analysis is main's, byte for byte: in the pool, the plain
and per-query encodings differ on those six files only. Under `RUSTDL_NONSIMPLE_REPORT=1`, a
retried analysis's report line ends in ` retry=minimised`.

**A surface without the retry can disagree with one that has it.** `cap_lp3_abox` (`cap_lp3`
plus `ClassAssertion(:Q :i)`; `HermiT`: inconsistent): `consistent` holds the scope, encodes and
says `inconsistent`. `realize` does not: it takes the consistency wedge's model and types `i` as
`Q` only, as if the ontology were consistent, signalled by `relies_on_trusted_consistency:
true` and its stderr note. Before #674's scope change, `instances`, `instance` and
`instances-expr` of `P` (or `X`, `Z`, `D`) answered nothing (or "no") where the inconsistent
ontology entails `i`, signalled only by the #712 note, and `prove P ⊑ ⊥` answered `entailed:
false`. They now hold the scope and report the inconsistency (`instance`, `instances`) or prove
it.

**What the retry costs, and how to turn it off (#791).** The retry adds no tableau search, but
when it succeeds the encoding applies, and the encoded ontology costs more to prepare and
search. On `ore_ont_1066` (39,096 added axioms, 5,571 state classes):
- `instances` of a told class: 43 → 58 CPU-s (median of 3), peak RSS 0.47 → 1.38 GB;
- `prove C ⊑ ⊥`, which answered under a 60 s cap before, now passes it; at 300 s it answers
  `not-entailed` in 63 CPU-s.

The automata themselves are small: the minimised analysis on 1066 has 209 states and runs
before the 11 s mark in both arms. The bounds:
- each component's ε-automaton is capped at `max(16 × role_cap, 1024)` states;
- the read automata are capped by `RUSTDL_NONSIMPLE_MAX_ROLE_STATES` and
  `RUSTDL_NONSIMPLE_MAX_STATES`;
- the unread ones together are capped at 64 × the total cap (262,144 at the defaults; #791);
- the encoding's output is capped by `RUSTDL_NONSIMPLE_MAX_AXIOMS` (250,000).

Past any of these the retry fails and the query keeps main's unencoded fallback. The search
that follows runs under the query's existing deadlines and node caps.

**A failed retry is not itself signalled.** #712 counts only main-tableau `Sat`s that rested on
a pair block in an unencoded context. It does not count analyses that fell back. So a query
whose answer needed no such block says nothing, and only `RUSTDL_NONSIMPLE_REPORT=1` shows the
fallback (`state_cap=true`).

At `RUSTDL_NONSIMPLE_MAX_STATES=64`, the 8,400 unread states in `cap_lp3`
exceed the 4,096 unread-state budget. With 65,537 unrelated transitive roles
the same happens at the default budget of 262,144. The fallback now answers
`unsat` for Q and `sat` for Z in both cases. The CLI test
`a_retry_past_the_unread_cap_still_checks_the_chain_prefix` also forces
a total cap of 1, too small even for the reader.

There is no memory guard: the RSS goes to the encoded ontology's preparation and search, not
to the automata, and no portable guard can cap a process's RSS from inside a library call. A
query's wall time is likewise not bounded by one deadline across preparation and search, as
before #791.

`RUSTDL_NONSIMPLE_STATE_CAP_RETRY=0` disables both the retry and the fallback prefix check.
- `prove`, `instance`, `instances` and `instances-expr` answer as before #791;
- `sat`, `subclass` and the other scoped surfaces answer as before #719.

**Why `classify` and `realize` keep the fallback: residual B.** Encoded, `ro`'s `classify`
loses its completeness signals, with the same content (49 rows, 0 unsat) and 0.21 → 1.5 CPU-s:
- 24 pairs hit the 5 ms per-pair budget;
- the consistency probe gives up, so `incomplete` and `consistency_undetermined` turn true.

The encoded regime's per-pair search is slower than the unencoded one: `slow55` `sat C3` takes
1.9 s at the default and 0.07 s with `RUSTDL_NONSIMPLE_REGIME=0`. Until that is fixed, these
surfaces run main's fallback: unencoded, with #712's count. There, `classify` on `cap_lp3` and
`cap_lp3_hier` still misses `Q` and `P` (`HermiT`: unsat), as on main. The miss is reported only
as `trusted_sat_refutations` > 0 and `completeness_guaranteed: false`.

**Cost on the per-query surfaces:**
- `ro`'s `sat-expr RO_0002532`: 2.2 → 1.1 CPU-s;
- `ro`'s `consistent`: 0.2 → 0.8;
- `cap_lp9_12`'s `Q`: 2 → 15 (`unsat` where it read a counted `sat`).

**The seed.** The wedge's seed saturation now reads the encoding without its universal states
(`⊤ ⊑ X`, a range or `∃R.⊤` domain that cannot go on letters). The EL saturator gave every
class each `∀`-key reachable from them, classes × keys: ~11M subsumer pairs on `ro`'s encoding,
which did not finish in 150 s. This changes the seed input of every encoding with universal
states, including the 64 pool files that encode on main with them; galen and wine have none.

`classify` still misses some of these unsat classes at the defaults (#661): its unsat probe
trusts the wedge's label model, and the wedge's own pair blocking has the same defect. On the
`nonsimple_tableau` fixtures `par1t` misses `Q`, and `inv1t`, `ch2`, `ch3` and `ch2_trans` miss
`P` and `Q`. `late1` (`tableau_parent_eq`, encoded) lists only `G2` and misses `P`, `PM`, `Q` and
`X` (`HermiT`), and there #751's `RUSTDL_WEDGE_BLOCK_VALIDATE=1` validates all 86 wedge `Sat`
exits and flags nothing (the #674 scoping review; routed to #661). It withholds `completeness_guaranteed` there, and with `RUSTDL_UNSAT_VIA_LABELS=0`
(or the wedge off, or `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`) it gives `HermiT`'s set. `consistent`
had the same residual: with an individual typed with the unsat `Q`, `inv1t`, `ch2`, `ch3` and
`ch2_trans` read `consistent` on the consistency wedge's model, with
`relies_on_trusted_consistency: true`, where `HermiT` says inconsistent. Fixed at the defaults by
#661's consistency half (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`): a consistency-wedge `Sat`
whose graph holds a non-equality block is decided on the main tableau within
`RUSTDL_WEDGE_BLOCK_VERIFY_MS`, and all six give `HermiT`'s verdict. A give-up there keeps the
wedge's flagged `consistent` (#686's `d28`, also inconsistent per `HermiT`, is one). Pinned in
`crates/owl-dl-cli/tests/nonsimple_regime_cli.rs` and `wedge_consistency_blocks_cli.rs`.

**Fix directions:** the wedge's pair blocking for `classify` (#661's classify half, see
`wedge-trusted-sat-not-validated.md`); a signal when a tableau `Sat` is reached
outside the regime with inverse reading on (still needed for the fallbacks above).
