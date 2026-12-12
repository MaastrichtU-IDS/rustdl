# Tableau pair-blocking outside the #664 regime: a wrong `sat` with no signal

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

No field reports it: the answer comes with `incomplete: false`, nothing dropped, and the
per-pair surfaces say nothing. `classify` trusts the wedge's `Sat` on these shapes (#661), so
it withholds `completeness_guaranteed` there, but `sat`, `subclass` and `explain` do not.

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

The historical gate still runs, with the same wrong `sat`, when:

- the encoding does not apply (`rustdl nonsimple-report` prints `encodable=` other than `yes`:
  a state or output cap, a non-regular RBox, a decomposed chain it cannot read back, or
  `out_of_profile`: a non-simple role in a cardinality restriction other than `≥ 1`, functional
  and inverse functional included, in `ObjectHasSelf`, `DisjointObjectProperties`, asymmetry or
  irreflexivity);
- a query interns a `∀` or `≤` over a non-simple role after preparation (a "late unencoded
  reader", e.g. `property_values` for a role with no probe family): that query runs unencoded
  and `RUSTDL_TRACE=1` prints `tableau: late unencoded reader, this query runs unencoded (#671)`.

In those unencoded contexts the edge-role-set comparison is one-sided on the role chains' `sup`
roles (#712). The chain rule puts them on an expanded node's parent edge (`ro`: a fresh node's
edge `{r363}`, every blocker's `{r99, r363, r365, r99⁻, r365⁻}`), so full equality never blocked
a fresh node and `ro`'s per-query `sat` ran to its deadline. Now simple roles must still be equal
(so `ml2t` stays `unsat` with the encoding off), and every `sup` role on the blocked node's edge
must also be on the blocker's; the blocker's edge may carry more.

A symmetric filter (leaving the `sup` roles out on both sides, the first version of #714) was
wrong in profile (`lp1`, from Fable's review): a chain can put a `sup` role on the blocked node's
edge from the parent's side. `a⁻∘a ⊑ q` gives the parent a `q`-loop, `q∘r ⊑ s` puts `s` on the
blocked edge beside `r`, and `s∘r ⊑ t` under `∀t.C` then never fired below the blocked node, so
`Q` read `sat` where `HermiT` says unsat (`cap_lp1`, unencoded at the defaults by a state cap:
`consistent: true` where `HermiT` says inconsistent).

What the one-sided rule gives: under equal parent labels, whatever the blocked node's edge feeds
into a chain or a `∀` through its `sup` roles, the blocker's edge fed too. What is not proven: that
every consequence of a chain reaching past the parent pair (the grandparent's edges, which pair
blocking does not compare) is covered. That is why such a `Sat` is counted.

A merge can also put a `sup` role on an edge. Under OWL 2 DL none can (a merge needs a `≤` or a
functional role, which must be simple, and so are its sub-roles). On input that breaks that
restriction (#692's `nonsimple_out_of_profile` > 0, `ml2t_sup`) the filter is off and the full
comparison runs, as before #712, hang included.

A `Sat` that rested on a block holding only through the one-sided comparison is counted in
`unencoded_chain_block_sats` (JSON of `classify`, `consistent`, `realize`, `sat-expr`,
`subclass-expr`; a stderr note on every command; the soundness net reads it as a signal), and
`consistent` keeps `relies_on_trusted_consistency` on it. The count covers these blocks only: a
`Sat` with the count at 0 is not thereby guaranteed (the `par1` and `inv1` rows below read `sat`
with it at 0). Pinned in `crates/owl-dl-cli/tests/tableau_parent_eq_cli.rs` (`uc1`, `uc1a`,
`ml2t`, `lp1`, `cap_lp1`, `cap_lp1a` and controls, and `ml2t_sup` for the out-of-profile gate).

`classify` still misses some of these unsat classes at the defaults (#661): its unsat probe
trusts the wedge's label model, and the wedge's own pair blocking has the same defect. On the
`nonsimple_tableau` fixtures `par1t` misses `Q`, and `inv1t`, `ch2`, `ch3` and `ch2_trans` miss
`P` and `Q`. It withholds `completeness_guaranteed` there, and with `RUSTDL_UNSAT_VIA_LABELS=0`
(or the wedge off, or `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`) it gives `HermiT`'s set. `consistent`
had the same residual: with an individual typed with the unsat `Q`, `inv1t`, `ch2`, `ch3` and
`ch2_trans` read `consistent` on the consistency wedge's model, with
`relies_on_trusted_consistency: true`, where `HermiT` says inconsistent. Fixed at the defaults by
#661's consistency half (`RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS`): a consistency-wedge `Sat`
whose graph holds a non-equality block is decided on the main tableau within
`RUSTDL_WEDGE_BLOCK_VERIFY_MS`, and all six give `HermiT`'s verdict. A give-up there keeps the
wedge's flagged `consistent` (#686's `d28`, also inconsistent per `HermiT`, is one). Pinned in
`crates/owl-dl-cli/tests/nonsimple_regime_cli.rs` and `wedge_consistency_blocks_cli.rs`.

**Fix directions:** the wedge's pair blocking for `classify` (#661's classify half); a signal when a tableau `Sat` is reached
outside the regime with inverse reading on (still needed for the fallbacks above).
