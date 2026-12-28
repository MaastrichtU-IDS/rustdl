# SWRL (DL-safe) rules: design (2026-12-27)

Until now conversion dropped every `DLSafeRule`. This adds parsing and full application of
rules with class, object property, `sameAs` and `differentFrom` atoms, and of the data atoms
the datatype layer expresses exactly.

## Semantics

A rule `B1, …, Bn → H1, …, Hm` holds in an interpretation when every assignment of its
individual variables to NAMED individuals that satisfies all `Bi` satisfies all `Hj`.

* **Named** = an `IRI`-named individual in the signature: assertions, nominals (`ObjectOneOf`,
  `ObjectHasValue`), rule constants, or a bare `Declaration(NamedIndividual(..))`. HermiT and KM
  agree on all four. Ontologies with no named individual satisfy every rule that has a variable.
* **Anonymous individuals** are not in the range of variables (HermiT, KM). A variable still
  matches an anonymous individual that is *equal* to a named one, as equality is semantic.
  An anonymous individual written as a rule constant denotes itself.
* **Undeclared individuals** count as soon as an axiom mentions them.
* **Head-only variables** are universally quantified like the others (KM does this; HermiT refuses such a
  rule).
* **Empty head** = contradiction; **empty body** = the head always holds. (HermiT silently
  ignores a rule with an empty head; KM drops it. Tests against them use `owl:Nothing(a)`.)
* **Non-simple roles** in the body match every edge the role axioms entail. (HermiT matches
  told and derived edges only and misses, e.g., `r(a,c)` from a transitive `r`; KM is right.)
* **Data variables** range over all data values (HermiT, KM).

## Where: a source-to-source lowering before conversion

`owl_dl_core::rules::lower` rewrites an ontology that has rules into one that has ordinary
axioms instead, and `convert_ontology` converts that. Every engine, gate and query then sees
nothing but SROIQ axioms it already handles or already refuses; no engine learns about rules, so
no gate can admit one it ignores (the D10 shape). An ontology without a rule takes the old path
untouched.

Alternatives:

| | size | verdict |
|---|---|---|
| full grounding: one ground disjunction per assignment | `n^v` per rule | rejected: ORE rules have 9 to 13 variables |
| lazy instantiation in each engine (HermiT's `Named(x)` DL-clauses) | none | needs joins, dependency sets and blocking rules in the saturator, the ABox saturator, the wedge and the tableau, and in every gate; rejected for now |
| **rolling up with a marker class, grounding only what a tree cannot express** | `n^g`, `g` usually 0 or 1 | chosen |

### The rolled-up form

A fresh class `N` is asserted of every named individual. A model of the original extends to one
of the lowering by reading `N` as exactly the named individuals; conversely `N` contains them in
every model of the lowering. So replacing "x is named" by `N(x)` is a conservative extension.

For each rule and each head atom (a rule with several head atoms is several rules):

1. `sameAs` in the body, and `differentFrom` in the head (`→ t≠u` is `t=u → ⊥`), are removed
   by substituting one term for the other. `differentFrom(t,u)` in the body is the class atom
   `¬{u}(t)`.
2. Choose the smallest set `G` of variables to ground so that the rest is a tree: the body's role
   atoms form a forest over the free variables (occurrences of ground terms are leaves), every
   `differentFrom` and every binary head atom has a ground side, and no free variable has
   an atom `r(x,x)`. `r(x,y), s(y,z) → t(x,z)` grounds `z` only.
3. For each assignment of `G`, fold the body bottom-up from the head's subject into
   elementary axioms with fresh classes: `C1 ⊓ … ⊓ Ck ⊑ M`, `∃r.M ⊑ M'`, finally
   `N ⊓ … ⊑ H` with `H` one of `C`, `∃r.{b}`, `{b}`, `⊥`. The fresh classes are least
   fixpoints of their definitions in the intended extension, so this is conservative too, and it
   keeps the axioms in the lazily fired shapes the engines absorb.
4. A body part not connected to the head's subject is reached through a fresh role `L` and a hub
   `h` (some individual): `L(t,h)` for every individual `t`, and the conjunct
   `∃L.({h} ⊓ ∃L⁻.K)`. `L` := everything × everything is the conservative extension.

Every negative occurrence of a role is `∃r.M ⊑ M'`, so non-simple roles, inverse roles,
equality merging, dependency sets and blocking are the engines' ordinary business.

Fresh names live under `urn:rustdl-rule:` (reserved, like `urn:rustdl-dkey:`) and are left out of
every answer.

### Exact shortcuts

**Rules that cannot fire.** Suppose no axiom has a nominal, a positive property assertion between
individuals, a key or the universal role, and every rule is connected (role and `sameAs` atoms
connect all its variables and it has no constant). Take a model `I` of the ontology without rules
and build `I'`: one copy of `I` per class of equal named individuals, each named individual
interpreted in its own copy. SROIQ without nominals and the universal role is closed under
disjoint union, so `I'` is a model, with the same types and (in)equalities of individuals. In
`I'` two named individuals are joined by a role only if they are equal, so every rule instance is
equivalent to the one mapping all its variables to a single individual. Hence each rule may be
replaced by its *collapse* (all variables identified). A collapsed rule whose head atom is
also a body atom says nothing. This removes Uberon's three rules
(`part_of(x,y), in_left_side_of(y,z) → in_left_side_of(x,z)`) exactly, although Uberon has 49
class assertions. Queries that add class assertions, negative property assertions or
(in)equalities stay within the argument; a query with a nominal is converted with the ontology
and so fails the test.

**Instances no model needs** (`rules/reach.rs`). Grounding `z` in
`r(x,y), s(y,z) → t(x,z)` writes axioms for every named individual, though most have no incoming
`s`. Suppose the ontology and the rules have no nominal, key, `Self`, reflexive role, universal
role or `differentFrom` in a body, and count over no composed role. Let `E` be the edges between names that an assertion or a rule
head accounts for, closed under the role hierarchy, and let `Q` be an equivalence on names with
the asserted equalities, those of rule heads, and, for a role `s` that is counted or below a
counted one, all `s`-neighbours of one name. Take a model `I` and unravel it: one root for each
`Q`-class of names that `I` identifies, and below each root a tree of copies. For a node `x` over
`d` and a neighbour `e` of `d`, exactly one neighbour of `x` over `e` carries the counted roles:
the root of `b` if `b` denotes `e` and `(a,b)` is a counted edge of `E`, else a copy. The other
roles are carried by a copy, and also by the root of `b` where `E` accounts for that very role.
This is a counting bisimulation, so the axioms, types, negative assertions and inequalities stay
true; chains and transitivity are closed afterwards and still project into `I`. In the result
an edge of a simple role `r` between names is in `E` under `r`, or is a counted edge of `E` and `r` is
above a counted role; an edge of a role above a chain stays within a connected part of `E`. A rule
instance that needs any other edge holds in this model, so it need not be written. `E` and `Q` grow
with the heads of the instances that are written, up to a fixpoint. A clause without any instance
left says nothing. The argument allows a question to add types, negative property assertions,
inequalities and unnamed elements, but not equalities: `different_individuals`, which does,
converts with every instance (`keep_all_instances`). Search beyond a fixed number of steps
falls back to every instance.

**Classification.** Let `O` have no nominal outside its class assertions and no universal role,
and let `O` plus its rules be consistent. Then the rules add no class subsumption: join a model
of both (which interprets the individuals) with a counter-model of `C ⊑ D` for `O`. So conversion
also provides the ontology without its rules (`InternalOntology::beside_rules`), and `classify`,
once the consistency check with the rules has passed, classifies that. An ontology with rules over
a nominal-free TBox therefore costs one more consistency check, and keeps its fragment.
`sat`, `subclass` and their `-expr` forms do the same (an expression with a nominal turns it off); there the consistency check with the rules is
the lazy one (#369), and it runs after a negative answer too, because a counter-model without
the rules does not show the whole consistent.

**Listings.** An axiom `C ≡ {a, …}` is no nominal for these shortcuts if `C` occurs nowhere else
but in a declaration, in `C(a)` for a listed `a`, and as the whole left side of a `SubClassOf`.
Take a model in which the axiom is replaced by the assertions `C(a), …` and make `C` the set of
the listed individuals: the other axioms with `C` hold of a smaller `C` too, so this is a model
of the axiom. Only `C ⊑ D` can then depend on the rules, through the types of `a, …`. So
`subclass` and `sat` leave the rules out for every other class, and the ontology is classified without its rules only if no role edge, possible equality or rule
instance meets a listed individual (`Reach::apart`): their parts of a model can then be taken
from a model without the rules. RO has one such axiom and 25 rules; its `Self` leaves the second
part open, and the next paragraph's check of the listed class closes it.

**Rules last** (`RUSTDL_RULES_LAST`, on; `rules_last.rs`). Consistency is first asked of the
ontology without the rules, plus a name for each class expression in them (`CE ⊑ Q` in a body,
`Q ⊑ CE` in a head). If the wedge has a model of that, every rule instance over the named
individuals is evaluated on it. If all hold, it is a model of the rules too, and the answer has the
trust of any wedge `Sat`, with the same signals. Otherwise the missing heads are asserted, closed
under the rules, and the wedge runs again (at most 12 times). A model of the ontology
with these assertions is one of the ontology, so a passed check proves consistency whatever was
asserted, while a clash proves something only if nothing was. In every other case (a violated rule
with no head, a clash after an assertion, a budget) the lowered rules decide, as before.

An atom in doubt must make a body true and a head false:

* a class is in the label of an individual's node, or false in the model;
* a role in a body is read from the least closure of the edges under the role axioms (hierarchy,
  inverse, symmetric, transitive, reflexive, chains), over the whole graph, unnamed nodes
  included, with every node identified with all that could block it. The unravelled model maps onto
  that quotient, so no path of the model is missed;
* a role in a head is read from the closure over edges between individuals only.

It is not used with a universal role, with `complex_disjoint` tiers, or where a wedge model may
break a count of data values: there the usual route verifies the wedge's model on the main tableau,
which would be another model than the one the rules were checked on. (`ore_ont_8250` is such a case.)

A class query is consistency with one more element. An individual that is in `C` and not in `D`
in some checked model refutes `C ⊑ D`; then `¬D` is asserted of the individuals in `C`; only then an unnamed
element is added. A query is answered so only when the wedge dropped no clause. `classify`
takes the classification without the rules, and shows for each listed class, by such models, that
the rules add no superclass; these pairs count as `trusted_sat_refutations`. If one is left open it
classifies with the lowered rules.

The check has half of the time its caller would give the wedge, and the evaluation of the rules reads
the same deadline. The usual route after it has its whole budget: where the wedge finds no model
without the rules in time, a query costs at most half as much again, not twice as much.

**Rules cut at a grounded variable.** The fold of a body normally goes on from a grounded
variable to all its neighbours. In a cycle through that variable this needs a second grounded
variable. The planner also tries the fold that stops there, where each neighbour states its
own atom with the individual (`∃r.{a}`). For `ore_ont_8250` (one such rule, 62 individuals) this
writes 1,054 axioms instead of 65,348.

**What makes the engines split.** Two shapes made the tableau branch on every individual: a filler
with a negation (`differentFrom`), now first restricted to the successors of its role
(`∃r⁻.⊤`, implied); and a rule axiom absorbed on the class of all named individuals although it
had a more specific trigger (`ConceptPool::common_class` is now the last choice).

## Known cost

`r(x,y), r(y,z) → r(x,z)` over a chain of `n` individuals entails `n²/2` edges, each through its own
nominal: at 300 the consistency check ends without a verdict. The rule is not `Transitive(r)`, which
also speaks of unnamed individuals and makes `r` non-simple. An exact remedy, not built: where
only assertions and rules with nothing but role atoms over uncounted simple roles account for `E`,
every edge of `E` is entailed, so such rules could be replaced by the assertions `E`. `prove` would
then need the premises of each assertion, not one rule.

## What stays dropped (the whole rule, with the reason)

* a built-in atom: `Rule: SWRL built-in atom`;
* a data variable used in the head, shared by two property atoms, or not bound by a property atom:
  `Rule: SWRL data variable outside one data property atom`;
* a class atom, data range or literal that conversion does not represent exactly:
  `Rule: unsupported concept/data range in a SWRL atom`;
* a data range atom over a literal: `Rule: SWRL data range atom on a literal`;
* an instance that does not fold (not known to happen; a guard):
  `Rule: SWRL rule with an instance of no tree form`;
* a rule for which no plan is found within the search limit: `Rule: SWRL rule with too many variables`;
* past the grounding budget (`RUSTDL_RULE_GROUNDING_MAX` axioms per ontology, cheapest rules
  first): `Rule: SWRL grounding budget`.

`d(x, "v")` is the class atom `DataHasValue(d "v")(x)`; `d(x, ?v), D1(?v), …` with `?v` used
nowhere else is `DataSomeValuesFrom(d D1 ⊓ …)(x)`. Both are exact.

## Surfaces that read the source instead of the converted ontology

`justify`, `laconic`, `repair` and `diagnose` search over source axioms and re-convert, so a rule is
an axiom like any other; module extraction must add a rule's names to the signature. `prove`
maps an axiom of the lowering back to its rule. `property_gaps` reports that rules can entail
relations its structural closures do not see. `finite-model` refuses rules.
