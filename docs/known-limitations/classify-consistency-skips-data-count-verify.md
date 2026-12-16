# classify trusts the consistency wedge's model on an ABox that counts data values

**Status:** open (#730), signalled. A wrong `consistent: true` from `classify`, never a
wrong `false`. Found in Fable's review of #729 (#722); it was already on main (`388138a1`).

The consistency wedge does not count data values. #344 handles that for `consistent` and
for the single queries (`PreparedOntology::query_consistency`): where the ontology counts
data values (`pool_has_dkey_counting`), a wedge `Sat` is checked by one bounded run of the
main tableau, which does count them. `classify` decides consistency on another route
(`classify_inconsistency_precheck_capturing`, route 2), and there a wedge `Sat` decides "consistent"
without that check.

| `ABox` | HermiT, Konclude | `consistent` | `classify --json` |
|---|---|---|---|
| `i : ≤1 p.{1, 2}`, `p(i, 1)`, `p(i, 2)` (#344's own case) | inconsistent | inconsistent | `consistent: true` |
| `i : ≤2 p`, `p(i, 1)`, `p(i, 2)`, `i : ≥1 p.{3, 4}` (Fable's `a_min2_pos`) | inconsistent | inconsistent since #729; consistent on main | `consistent: true` |

The second row needs #729's unqualified limit to be decided at all, so on main both
commands are wrong there and agree with each other.

## Signal

`classify --json` reports `relies_on_trusted_consistency: true` on both rows, and the
classify banner prints the note "classify took the ontology as consistent on the
consistency wedge's model alone …". `completeness_guaranteed` is `false`. So a caller
can tell, but `consistent` itself is wrong.

## Why it is not fixed here

The fix is to run #344's check in classify's route 2 too, where
`wedge_model_skips_data_counting` holds: a main-tableau clash makes the ontology
inconsistent; a give-up keeps the wedge's answer, which stays flagged. That adds a
bounded main-tableau run to classify on every ontology with an `ABox` that counts data
values, so it needs its own corpus sweep and isn't part of #729.
