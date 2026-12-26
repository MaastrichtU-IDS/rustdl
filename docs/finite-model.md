# Finding a finite model

Use this standalone diagnostic on a complete OWL Functional Syntax document.
Give zero, one or two full class IRIs without angle brackets. The examples ask
for consistency, an instance of A, and an instance of A outside B, respectively.

```sh
rustdl finite-model example.ofn --max-size 4 --timeout-ms 1000
rustdl finite-model example.ofn urn:A --max-size 4 --timeout-ms 1000 --model
rustdl finite-model example.ofn urn:A urn:B --max-size 4 --timeout-ms 1000 --json --model
```

The search tries every size from 1 through `--max-size` (1–16) in order.
The millisecond budget covers encoding and solving across sizes. Checks are
cooperative. Input validation and independent model checking can take extra time.
Zero milliseconds stops before search. Existing reasoning commands are unchanged.

| JSON `outcome` | Exit | Meaning |
| --- | --- | --- |
| `checked` | 0 | A model of the original axioms proves the query result in `proof` (`consistent`, `satisfiable`, or `not_subsumed`). |
| `no_model_up_to` | 3 | No witness was found through `max_size`. Larger or infinite models may exist. |
| `limit` | 3 | The search budget expired. |
| `unsupported` | 3 | See `reasons` for input or coverage problems. |

Only `checked` is a proof. No other outcome establishes inconsistency, class
emptiness or subsumption. An I/O error or rejected solver candidate exits 1
with an error on stderr. Invalid arguments exit 2.

With `--model`, a checked result includes the interpretation, printed as JSON
even in text mode. Elements are numbered from zero through `size - 1`.
`classes` lists members, `properties` lists ordered pairs, and `individuals`
maps names to elements. Distinct names can denote the same element. Omitted
ordinary classes and properties have empty extensions. OWL top and bottom
classes and object properties have their fixed meanings.

## Coverage

Supports subclass, equivalent and disjoint classes, Boolean expressions,
nominals, some, all, value, self and qualified or unqualified object cardinalities.
Object properties may be inverted. Supported axioms include subproperties,
two-property chains, binary property equivalence, inverse properties, domain,
range, symmetry, irreflexivity, transitivity, class assertions, positive and
negative object property assertions, and same or different named individuals.

Declarations and annotations impose no logical constraints. Data properties and
datatypes, anonymous individuals, keys, rules, imports, repeated set operands,
nesting over 64 and unlisted logical forms are unsupported. The command rejects
conversion losses and other serializations, including RDF/XML, where an incomplete
read could hide axioms. It assumes well-formed OWL vocabulary and does not
validate the full OWL 2 DL profile.
