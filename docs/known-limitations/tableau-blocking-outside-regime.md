# Tableau pair-blocking outside the #664 regime: a wrong `sat` with no signal

**Status: OPEN by default.** Scope of #664 step A. The chain half is fixed behind two flags
(#671 PR 4): the encoding, on by default since #671 PR 5, and the regime lift, still off (#674).
See "Behind the #671 flags" below.

#664 made the main tableau's pair-blocking read the parent edge the way the blocked node's
unravelled copy would: parents equal on `Rel(E)`, equal edge-role sets, indirect blocking,
no suspended blocker, generate-last. That condition is only used in the **blocking regime**:
the ontology has some inverse reading and no role chain (`regime.rs`). A
`TransitiveObjectProperty` is lowered to the chain `r∘r ⊑ r`, so it leaves the regime too.

Outside the regime the historical subset condition runs (with edge-role-set equality when
inverses are read). With a role chain no parent condition is enough: a chain carries a
requirement past the parent (`late1`, #671). So the #664 shapes still read an unsat class
satisfiable once the ontology also declares an unrelated chain or transitive role:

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

The encoding is on by default since #671 PR 5 (`RUSTDL_NONSIMPLE_ENCODE=0` turns it off). With
`RUSTDL_NONSIMPLE_REGIME=1` as well (still default off; #674) the tableau prepares from the
automaton encoding (every `∀` over a non-simple role is a run of state classes, so no
requirement travels along a chain edge), suppresses chain edges between tree nodes, and the
regime admits chains. All four rows above then read `unsat`, as HermiT does, and `late1`'s
`PM` is found with the encoding alone too, so at default flags. The report line gains
`encoded=true lift=…`.

The historical gate still runs, with the same wrong `sat`, when:

- the encoding does not apply (`rustdl nonsimple-report` prints `encodable=` other than `yes`:
  a state or output cap, a non-regular RBox, a decomposed chain it cannot read back);
- a query interns a `∀` or `≤` over a non-simple role after preparation (a "late unencoded
  reader", e.g. `property_values` for a role with no probe family): that query runs unencoded
  and `RUSTDL_TRACE=1` prints `tableau: late unencoded reader, this query runs unencoded (#671)`.

**Fix directions:** flip the two #671 flags after a full corpus sweep; a signal when a tableau
`Sat` is reached outside the regime with inverse reading on (still needed for the fallbacks).
