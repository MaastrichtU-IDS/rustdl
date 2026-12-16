# String datatypes: what rustdl decides exactly

This page is for users. It says which string data ranges rustdl reasons about exactly, which
it weakens or drops, and how each answer tells you that something was left out. The design is
#722; the PRs are #723–#737 and the #722 PR4 hardening.

## Exact

These are decided exactly on every surface (`classify`, `consistent`, `realize`, `sat`,
`subclass`, the class-expression queries), with no signal:

- **`xsd:string`**, bare, as a `DataOneOf` of string literals, or restricted by `xsd:pattern`,
  `xsd:length`, `xsd:minLength` and `xsd:maxLength`. Several facets on one restriction
  intersect. Lengths count Unicode code points, and `maxLength 8000` costs two integers, not
  8,001 automaton states.
- **The six derived types** (`xsd:normalizedString`, `xsd:token`, `xsd:language`, `xsd:Name`,
  `xsd:NCName`, `xsd:NMTOKEN`), bare or with the same facets. Each is its XSD 1.1 pattern, so
  `xsd:language ⊑ xsd:NCName` and `xsd:Name ⊑ xsd:NMTOKEN` follow without being hand-coded.
  A derived literal (`"a"^^xsd:token`) is the string `"a"`, the same value as
  `"a"^^xsd:string`.
- **Patterns:** the full XSD 1.1 regular-expression grammar, with Unicode categories and
  blocks (`\p{L}`, `\p{IsBasicLatin}`), `\i \c \w \d` and their complements, and class
  subtraction (`[a-z-[aeiou]]`), at Unicode 16.0.0. Escapes are strict: `\~`, `\!` and `\a`
  are invalid, as XSD 1.1 says.
- **Booleans of string ranges:** `DataIntersectionOf` anywhere (under `∃`, `∀`, a Range, a
  data cardinality, a complement or a union); `DataComplementOf`; `DataUnionOf` under a
  top-level `∃`. An empty intersection is "no value": `∀p.(a+ ∩ b+)` is `∀p.⊥` (#722 PR4).
- **Counting:** `≥n` / `≤n` / `=n` over string ranges, `FunctionalDataProperty`, and string
  values in the ABox. A class that needs more distinct strings than a language holds (three
  values in `[ab]{1}`), or one value in three languages that meet two at a time but not all
  together, is unsatisfiable on the tableau.

## Weakened (kept as a weaker axiom)

A pattern rustdl cannot compile is replaced by its base type **only where that is sound**:
at a positive occurrence (a `SubClassOf` superclass, a class assertion, a Range), where a
larger range gives a weaker axiom. Elsewhere the axiom drops. This happens for:

- a pattern whose automaton exceeds the compile budget (16,384 states, 131,072
  transitions, 4,000,000 transitions before minimisation, or the work bound);
- pattern text over 4 KB, a counted repeat whose unrolled size passes 20,000, or nesting
  deeper than 200;
- an unknown Unicode block name, or an invalid pattern.

**Signal:** `dropped` gets `"<kind>: approximated (string facet → xsd:string)"` (or names
the derived type: `xsd:token facet`, `xsd:language`), so `completeness_guaranteed` is false.

## Dropped (a signalled miss)

| shape | example | signal |
|---|---|---|
| `DataUnionOf` of string ranges outside a top-level `∃` (under `∀`, as a Range, in a complement, nested in an intersection) | `∀p.(a+ ∪ b+)` | `dropped: "<kind>: unsupported data range"` |
| `rdf:PlainLiteral` with facets (`pattern`, lengths, `rdf:langRange`) | `rdf:PlainLiteral[pattern "a+.*"]` | `dropped` |
| an ill-typed literal (outside its type's lexical space) | `"a b"^^xsd:NCName` | `dropped` (OWL 2 makes the ontology inconsistent; rustdl drops the literal, for every datatype) |
| a non-positive occurrence of a pattern that cannot be compiled | see *Weakened* | `dropped` |

Each is in `docs/known-limitations/` (string unions and PlainLiteral facets in
`string-unions-and-plain-literal-facets.md`).

## Not decided on every path

- **Three string ranges that meet two at a time but not all together**, in a Horn ontology
  that `classify` answers on its EL saturation fast path. The fast path has no per-node string
  check, so the class is not reported unsat there. The single-class queries (`sat`,
  `sat-expr`) decide it. **Signal:** `completeness_guaranteed: false` (the data case-split
  risk, #589). See `docs/known-limitations/string-triple-on-the-saturation-fast-path.md`.
- **A relation between two languages over its budget.** Conversion relates every pair of
  string keys (subset, disjoint) under `RUSTDL_STRING_LANG_WORK`; a pair the budget cuts is
  related on the sound side (neither subset nor disjoint). **Signal:** `dropped: "string
  language: relation over budget"`.
- **A per-node string check over its budget.** The tableau's check on one node's string
  ranges runs under `RUSTDL_STRING_CHECK_WORK` per product; a cut product proves no clash.
  **Signal:** `string_check_incomplete` (a count; see below).

## Signals, per surface

| signal | meaning | where |
|---|---|---|
| `dropped` | an axiom was dropped or weakened (the key names why) | every surface's JSON; `completeness_guaranteed` is false while it is non-empty |
| `string_check_incomplete` | how many per-node string checks a budget cut | `classify`, `consistent`, `realize` (and `realize --properties`, #740), `instance(s)`, `sat`/`subclass` (through the consistency note), `property-hierarchy`, `disjoint` over properties (#740), `sat-expr`, `subclass-expr`, `instances-expr`: JSON field and a stderr warning; Rust `ClassificationStats`, `QueryStats`, `Realization`, `CeVerdict`, `CeInstances`, `PropertyClassification`; Python properties and `IncompleteQueryWarning` |
| `completeness_guaranteed` | false whenever any of the above is set, or any other reason applies | `classify`, the queries |
| `incomplete` | a deadline or a cap cut a pair or probe (timing, not strings) | `classify`. `disjoint` over classes, `individuals`, `property-values` and the justifier signal a string-check cut through `incomplete` only |

The ledger of every condition behind `completeness_guaranteed` is
`docs/assurance/completeness-guarantee-ledger.md` (rows 7, 12 and 15 are the string ones).

## Flags and budgets

| variable | default | effect |
|---|---|---|
| `RUSTDL_STRING_LANG_KEYS` | on | `=0`: string facets and derived types are weakened or dropped, as before #728 |
| `RUSTDL_STRING_LANG_WORK` | 50,000,000 | work units for relating string keys during one conversion |
| `RUSTDL_STRING_LANG_COUNT` | on | `=0`: the tableau's per-node string check is off (before #737) |
| `RUSTDL_STRING_CHECK_WORK` | 2,000,000 | work units for one per-node check product |
| `RUSTDL_STRING_FACET_WEAKENING` | on | `=0`: no weakening; every unconvertible string facet drops |

The defaults are pinned in `crates/owl-dl-reasoner/tests/flag_defaults.rs`. On the 79 ORE files
with a string facet, derived type or string enumeration, neither string budget was reached in
#737's run. 77 answered; 1123 and 934 hit the 240 s process timeout on both arms and are not
counted. That run predates the intersection lowering of #741, and the curated corpus was not
measured.

## How this is checked

- `crates/owl-dl-strings`: a differential against Xerces (5,360 patterns, 88,134
  class-boundary pairs) and against elementpath for the Unicode tables; property tests
  for the automaton algebra and for the front end on arbitrary text (`tests/robustness.rs`).
- `crates/owl-dl-reasoner/tests/string_*.rs`, `dp2_string_limit_ranges.rs` and
  `data_intersection_lowering.rs`: canaries in both directions, adjudicated by HermiT or by
  hand.
- The soundness net (`tests/soundness-net`, tier **H**): generated string-facet ontologies
  scored against **HermiT alone**. Konclude does not support `xsd:pattern`, so these
  fixtures have one oracle; their patterns stay in the ASCII subset where HermiT's reading
  and XSD 1.1 agree (`scripts/gen/gen.py`, `StringCase`), and HermiT is only shown
  intersections as named datatypes, since it misreads `≤n` over a `DataIntersectionOf`
  (`scripts/gen/README.md`). A single oracle never certifies a fixture complete.
