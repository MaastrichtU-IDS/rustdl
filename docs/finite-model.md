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

To keep the evidence, save the model as a certificate and check it later:

```sh
rustdl finite-model example.ofn urn:A urn:B --max-size 4 --timeout-ms 1000 --write-certificate cert.json
rustdl finite-model example.ofn urn:A urn:B --check-certificate cert.json
```

The search tries sizes in increasing order through `--max-size` (1–16), each
with a small allowance of solver conflicts. Sizes still open after a round are
tried again with four times the allowance. So the reported model is not always
the smallest one. `no_model_up_to` means that every size was refuted. A size
that is still open when the budget ends gives `limit`.

The range starts at 1 or the length of the longest `DifferentIndividuals` list,
whichever is larger. Each member of that list needs a distinct element.
If the upper bound is smaller, the command returns `no_model_up_to` without
calling the solver, even with a zero budget.

Only axioms that can matter for the query are encoded. An axiom is left out if
it holds whenever every name not needed so far is empty. This cannot hide a
model: any model of the encoded axioms extends to the whole ontology by leaving
the other names empty. If no size has a model of the encoded axioms, none has a
model of the ontology. The checker always reads every original axiom.

The millisecond budget covers this selection, encoding and solving across sizes.
Checks are cooperative. Reading, parsing, syntax screening, conversion and
independent model checking are outside the budget. Zero milliseconds stops
before any required search. **Memory use is unbounded by this command.** A
167 MB ORE file used about 1.9 GB.

| JSON `outcome` | Exit | Meaning |
| --- | --- | --- |
| `checked` | 0 | A model of the original axioms proves the query result in `proof` (`consistent`, `satisfiable`, or `not_subsumed`). |
| `no_model_up_to` | 3 | No witness was found through `max_size`. Larger or infinite models may exist. |
| `limit` | 3 | The search budget expired. |
| `unsupported` | 3 | See `reasons` for input or coverage problems. |
| `invalid_certificate` | 3 | See `reason`. The certificate proves nothing about the query. |

Only `checked` is a proof. No other outcome establishes inconsistency, class
emptiness or subsumption. An I/O error or rejected solver candidate exits 1
with an error on stderr. Invalid arguments exit 2.

With `--model`, a checked result includes the interpretation, printed as JSON
even in text mode. Elements are numbered from zero through `size - 1`.
`classes` lists members, `properties` lists ordered pairs, and `individuals`
maps names to elements. Distinct names can denote the same element. Every
class, object property and individual of the ontology is listed, with an empty
list for an empty extension. OWL top and bottom classes and object properties
have their fixed meanings and are never listed.

## Certificates

`--write-certificate OUT` saves a checked model and replaces an existing file.
Any other outcome writes nothing. `--check-certificate IN` needs the same
ontology file and the same query in the same order. It never searches, so it
takes no `--max-size` or `--timeout-ms`. A valid certificate gives `checked`.

A certificate is one JSON object. For
`Ontology(SubClassOf(<urn:B> <urn:A>))` and the query `urn:A urn:B`:

```json
{
  "format": "rustdl-finite-model",
  "version": 1,
  "ontology_sha256": "f8175defca89e3f65bba5f916e06485783d8ccaeeca5966b22648a82d0cc6459",
  "query": ["urn:A", "urn:B"],
  "model": {
    "size": 1,
    "classes": {"urn:A": [0], "urn:B": []},
    "properties": {},
    "individuals": {}
  }
}
```

- `ontology_sha256` is the SHA-256 of the ontology file, byte for byte. Changed
  white space or line endings count as a different file.
- `query` holds zero, one or two class IRIs, as on the command line.
- `model` is the full interpretation described above.

All fields are required and others are refused. A new `version` marks any
change of the format, and unknown versions are refused.

The check reads the ontology with the same coverage rules as a search. If it is
incomplete or unsupported, the outcome is `unsupported` whatever the certificate
says. The check then compares the format, version, digest and query, requires
exactly the names of the ontology, and evaluates every axiom and the query on
the model with the independent checker. The file is not signed, and it need not
be trusted: a hand-written certificate is accepted only if its model is correct.

A query class that is not in the ontology is reported first: an error on stderr,
exit 1 and no JSON, even if the ontology is also unsupported.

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
