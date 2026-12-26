# Finding a finite model

Use this standalone diagnostic on a complete OWL Functional Syntax document.
Give zero, one or two full class IRIs without angle brackets. The examples ask
for consistency, an instance of A, and an instance of A outside B, respectively.

```sh
rustdl finite-model example.ofn --max-size 4 --timeout-ms 1000
rustdl finite-model example.ofn urn:A --max-size 4 --timeout-ms 1000 --model
rustdl finite-model example.ofn urn:A urn:B --max-size 4 --timeout-ms 1000 --json --model
```

Each query IRI must occur as a class in the file, including in a declaration
or nested expression. The built-ins `owl:Thing` and `owl:Nothing` are always
available. An unknown class gives an error on stderr and exit 1.

The search tries sizes in increasing order through `--max-size` (1–16).
It starts at 1 or the length of the longest `DifferentIndividuals` list,
whichever is larger. Each member of that list needs a distinct element.
If the upper bound is smaller, the command returns `no_model_up_to` without
calling the solver, even with a zero budget.

The millisecond budget covers encoding and solving across sizes. Checks are
cooperative. Reading, parsing, syntax screening, conversion and independent
model checking are outside the budget. Zero milliseconds stops before any
required search. **Memory use is unbounded by this command.** A 40,000-axiom
file used about 1.5 GB during review.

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
nesting over 64 and unlisted logical forms are unsupported. The syntax screen
rejects `DisjointClasses` lists over 1,024 operands before conversion because
the work can grow quadratically. In the OWL, RDF, RDFS and XSD namespaces,
only built-ins in their proper entity positions are accepted. The command rejects
conversion losses and other serializations, including RDF/XML, where an incomplete
read could hide axioms. It does not validate the full OWL 2 DL profile.
