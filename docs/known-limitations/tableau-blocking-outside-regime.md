# Tableau pair-blocking outside the #664 regime: a wrong `sat` with no signal

**Status: OPEN.** Scope of #664 step A; the chain half needs #671.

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

**Fix directions:** a signal when a tableau `Sat` is reached outside the regime with inverse
reading on; or #671 (an automaton encoding of `∀` over non-simple roles), after which the
regime can admit chains.
