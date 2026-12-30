# Changelog

All notable changes to rustdl are documented here. Format is based on
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); rustdl follows
[Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

### Added
- Experimental, off by default: `RUSTDL_SAT_INVERSE=1` makes the saturation engine follow inverse
  roles, by separate contexts for what a class says about its successors. On full Uberon,
  `classify --saturation-only` then finds 48 of the 169 subsumptions and 352 of the 495 empty
  classes it misses, for about 8 minutes of CPU instead of one, and 2.8 GB. It respects
  `--global-timeout-ms` and has bounds for its contexts and memory (`RUSTDL_SAT_INVERSE_MAX`). If it
  stops early, a note and the new `saturation_inverse_cuts` of the JSON outputs say so, and what it
  found stays. It does not change `completeness_guaranteed`. A command without a time limit can
  take minutes longer on an ontology made of many independent choices; `consistent` without one
  uses a sixteenth of the bounds, so that it takes some seconds there, not minutes.
- Experimental, off by default: `RUSTDL_SAT_UNION=1` makes the saturation engine rule out members of
  a union (`C ⊑ D₁ ⊔ D₂`, also from domains, ranges and covering axioms), by a clash or by trying the case.
  It turns on what `RUSTDL_SAT_INVERSE=1` does as well, and also helps ontologies without inverse roles.
  On full Uberon, `classify --saturation-only` then finds all 169 subsumptions and 495 empty
  classes it misses without it and the three counting and union rules below, for about 9 minutes of CPU and 3.1 GB. It keeps to the same
  time limit and bounds. If it stops early, or if the ontology is so large that it splits
  unions only for the classes and not for their successors, a note and the new `saturation_union_cuts` of the
  JSON outputs say so. It does not change `completeness_guaranteed`.
- SWRL rules are applied, by every command and in every input syntax, as DL-safe rules: their
  variables range over the named individuals. Class, object property, `sameAs`,
  `differentFrom` and data property atoms are supported. A rule with a built-in atom, or
  with a data variable that more than one atom uses, is still dropped as a whole and
  counted in `dropped` with its reason, as is a rule that would become more than
  `RUSTDL_RULE_GROUNDING_MAX` axioms (default 100,000; `0` drops every rule that says
  something). Rules are first checked on a model of the ontology without them, and reasoned with
  only if some instance fails there or is in doubt; a "consistent" from that check is reported
  as `relies_on_trusted_consistency`. `RUSTDL_RULES_LAST=0` turns the check off. On an ontology
  with many individuals or nominals, applying rules can still take much longer than skipping them did.
  A rule that closes a role under itself, such as `r(x,y), r(y,z) → r(x,z)`, is slow on long
  chains: `consistent` gives no verdict on 300 individuals in a row. `property-values` (Python:
  `object_property_values`) lists the object property assertions that rules derive; it proves
  each one and tries at most 10,000, for at most a minute. `realize --properties` and
  Python's `materialize_inferred_property_assertions` and
  `materialize_inferred_data_property_assertions` do not list the assertions that rules derive;
  they say so with a note or a `StructuralGapWarning`.
- [`rustdl finite-model`](docs/finite-model.md) searches bounded domains and independently
  checks witnesses for consistency, class satisfiability and failed subsumption.
- `rustdl finite-model --write-certificate` saves a checked model as a versioned JSON
  certificate. `--check-certificate` validates one against the original ontology and
  query without a search.
- Experimental, off by default: `RUSTDL_SHARED_MODEL=1` makes `classify` build a finite
  model shared by all classes, check it against the axioms of the input, and take
  non-subsumptions from it instead of searching a model per class. Pairs and classes the
  model leaves open are decided as before. It helps large ontologies outside the fragment
  saturation decides, needs an ontology without data axioms, `ObjectHasValue` and
  `SameIndividual`, and changes neither `completeness_guaranteed` nor the meaning of `incomplete`. The new
  `shared_model` object of `classify --json` says what it contributed, or why it was not used.
  An ontology that is too large to build for at once is done in batches of classes. A class
  for which the construction runs into a clash is reported empty once the wedge or the
  tableau proves that from the few axioms behind the clash.
  Its choices take at-most bounds into account, which decides ontologies with definitions by
  exact cardinalities. Besides the first and the last named class in a union it tries up to four
  between them, if at most 1,000 classes are undecided and it did not need batches. The
  flag works well together with `RUSTDL_SAT_INVERSE=1`, which proves many of the subsumptions
  the model leaves open; neither flag turns the other on.
- Experimental, off by default: `RUSTDL_SKIP_PROVEN_SEARCHES=1` makes `classify` skip the
  per-class search for classes whose saturation result is proved complete, because every
  axiom that can say something about them is in the fragment saturation decides. It helps
  large ontologies with few axioms outside that fragment, and does not change
  `completeness_guaranteed`. `RUSTDL_TRACE=1` prints how many classes were certified.
  Verdicts from certified classes are not counted in `trusted_sat_refutations`.
- Checking a finite model reads each class and property of the model once instead of once
  per use. On ORE certificates of size 16 the check took up to 36% of the command before
  and now takes about 5%. Verdicts, limits and the certificate format are unchanged.
- `rustdl finite-model` encodes only the axioms that can matter for the query, in a smaller
  form, and no longer waits to refute one size before it tries the next. With a 60 s
  budget, 210 instead of 197 of 215 queries over 43 ORE files gave a checked model.
  The model found is not always the smallest one. The checker, options, output wording and
  certificate format are unchanged.
- Diagnostic, hidden: `rustdl shared-model` builds one finite
  model for all classes of an ontology and checks it against the source axioms. It prints
  the classes that the model proves satisfiable and the superclasses left undecided, and
  certifies nothing when the ontology has anything the checker does not evaluate exactly.
- `RUSTDL_WEDGE_DISTRUST_INVALID=1` (off by default) stops `classify`, `consistent`,
  `realize` and the queries from trusting a hypertableau model that fails the block check.
  The main tableau decides instead, and a cut is reported as `incomplete`. This finds
  subsumptions and empty classes that are otherwise missed without a sign (#896). In
  `classify` the retries that fail get 20 s in all, also in a run without any time limit. `=2`
  also checks models the block check cannot judge (#892), which can be slow. Ontologies
  with nominals can still lose answers at either level. Before the main tableau is asked,
  the hypertableau searches once more, with a limit, without the blocks that broke its
  model. That answer is used only if it is a contradiction, or a model that passes the
  check of an ontology that its clauses state in full (`RUSTDL_WEDGE_INVALID_REPAIR=0`
  turns this off). `repaired` in `wedge_block_validation` counts those. The check itself no longer
  matches the domain and range axioms of every property at every node. The text output of
  `classify` now also says how many models the check could not judge.
- `RUSTDL_WEDGE_DISTRUST_GAPS=1` (off by default, used with `RUSTDL_WEDGE_DISTRUST_INVALID`)
  also lets the main tableau decide where the hypertableau's model touches something that
  its clauses leave out, such as an axiom with too many cases or a data range. `=2` adds
  nominals, `=3` also models that the block check cannot judge. These retries get 2 s per
  run in all, also in a run without any time limit; what is not decided by then is reported as `incomplete`, and the text output of
  `classify` says so in a line of its own. `uncovered` in `wedge_block_validation` counts
  those models.
- `RUSTDL_ID_SHALLOW_MATCHES=N` (off by default): the first, shallow searches for a class
  pair end after `N` clause matches instead of 5 ms, so the machine's load no longer
  chooses which of these searches answers. The limits per pair and per run still count time.

### Fixed
- `consistent`, `classify` and `realize` now find a contradiction that needs a count of data values,
  such as "at most the values 0 and 1" with a rule for "at most two values" that asks for the
  value 3 (#918). Where `data_case_split_risk` is set and the ontology has individuals, a
  "consistent" from the quick check is checked in the main tableau, for at most
  `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS` (1 second). If it is not enough, the answer
  and its signals stay as before. All the subsets that one search of `justify`, `repair` or
  `diagnose` tries share one such limit, which only checks that give up use. Once it is used up,
  `justify` and `repair` say so: `incomplete` and `data_values_undecided` are `true`, `minimal` is
  `false`, and "not entailed" is `unknown` (exit code 3). The single queries and the property hierarchies use the same
  check, and so does an answer from a model of the ontology without its SWRL rules.
  `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY=0` turns the check off.
- `relies_on_trusted_consistency` is now set for every "consistent" where `data_case_split_risk`
  is set and the ontology has individuals, also after a main-tableau model: the main tableau does
  not split data values by cases either, so that model proves nothing (#918). An inconsistent
  ontology could say `false` there.
- `data_case_split_risk` is now also set where a class condition counts data values, such as
  `SubClassOf(DataMaxCardinality(0 :d K) :T)` or `SubClassOf(DataMinCardinality(1 :d K) :T)`,
  and something else in the ontology limits or demands values of `:d`; also where
  `DataMaxCardinality(n :d K)` is one member of a union, a filler, or a superclass of a
  complex class; and where `DataMinCardinality(n :d K)` stands in such a place, or holds of an
  individual, and something follows from having any value of `:d` or limits its values to
  another range. `classify` can miss subclasses there, and gave no sign of it.
- `subclass`, `sat` and the pairs that `classify` tests in the tableau now find what follows from a
  data value that only a count demands: `U ⊑ ≥1 d.K` with `≥1 d ⊑ T`, a domain on a
  super-property of `d`, or `∃d.K ⊑ T`. The tableau makes no node for such a value, so these rules
  did not fire. This also held where the count is `=n`, or one case of a union.
  A `∀d.J` or a range `J` that holds beside the count is read as well: `U ⊑ ≥1 d.[0,9]`,
  `U ⊑ ∀d.[0,1]` and `∃d.[0,1] ⊑ T` give `U ⊑ T`.
- `property-hierarchy` names two more causes of missing inclusions in `structural_gaps`: a chain that can
  run along a single edge (`r ∘ r⁻ ∘ r ⊑ s` gives `r ⊑ s`; `object-chain-loop`), and a domain or range
  that is empty by its form, such as `A ⊓ B` with an empty `B` (`object-empty-property`,
  `data-empty-property`). `docs/known-limitations/property-hierarchy-silent-misses.md` lists what
  it still cannot name.
- The JSON of `sat-expr`, `subclass-expr` and `instances-expr` has the field `dropped`, as the other
  outputs do: the axioms that rustdl could not use, by kind, those of the query included.
  Before, only a warning on stderr said so.
- `justify --laconic` and the JSON of `justify` and `prove` keep a `DisjointUnion` that has one
  member (`DisjointUnion(A B B)`, or `owl:disjointUnionOf` with one class in RDF). It says `A ≡ B` and is
  written that way. Before, the justification in the JSON was an empty ontology.
- `individuals` (Python: `same_individuals`, `different_individuals`) reports an inconsistent ontology
  as an error, as the other commands do. It checked the ontology only after its own search had found a
  pair, so it printed empty lists for many inconsistent ontologies, and could list a pair as both the same
  and different when a rule or a functional property had merged it. The check now runs for every
  answer. If the search found nothing, each step of the check has two seconds
  (`RUSTDL_QUERY_LAZY_CONSISTENCY_MS`); if it does not finish, `consistency_undetermined` says so.
- `justify` and `repair` decide `subdata-property`, `equiv-data-property` and `disjoint-data-property`
  for every value (#917). They tested the value 0 only. An axiom about that value, such as
  `SubClassOf(DataHasValue(p 0) DataHasValue(q 0))`, was reported to entail `p ⊑ q`, and an inclusion
  or a disjointness that is in the ontology was reported as "not entailed" if the range of `p` excludes 0
  or `p` has no values. If the answer needs reasoning by cases over data values that rustdl does not do,
  it is now `unknown`, with exit code 3 and the new `data_values_undecided` in the JSON and in Python. `p ⊑ owl:topDataProperty`
  holds in every ontology, so its justification is empty.
- `justify` and `repair` no longer answer "not entailed" if a check lost an axiom because of the axioms
  that it adds to ask the query. A `HasKey` is used only beside assertions, so a query about property
  inclusion or disjointness, an object property value or disjoint classes turned it off, also where
  the key makes the ontology inconsistent and everything is entailed. That is now found. Otherwise
  the answer is `unknown`, and `dropped` (in Python `probe_dropped`) names the axiom.
- `justify` and `repair` find everything entailed, and show the rule, when an ontology is inconsistent
  because of a SWRL rule. For `subclass`, `equivalent`, `disjoint` and `unsat` they said "not entailed".
- `justify` and `repair` use the told lists of a data property's values also when one of the lists
  has values of several datatypes, which rustdl drops as an axiom. They said "not entailed" where the
  lists leave no value that could refute the query.
- The note about the universal role names both `owl:topObjectProperty` and `owl:topDataProperty`.
- `classify --saturation-only` could leave out a subsumption that follows from a union, and which one
  changed from run to run. If several unions rule out the same pair of classes (`A ⊑ B ⊔ C`,
  `B ⊑ A ⊔ D`, with `A ⊓ B` empty), the saturation engine took that into account for only one of
  them. `classify` without that option normally found the subsumption with its other engines.
- The saturation engine reads `ObjectMinCardinality(n R B)`, `n ≥ 2`, as one operand of a left side:
  `SubClassOf(ObjectIntersectionOf(A ObjectMinCardinality(2 R B)) C)`, and definitions. Before, it left
  out the whole axiom, so `--saturation-only` missed what follows (three subsumptions in Uberon).
- The saturation engine uses a told `ObjectMaxCardinality(k R E)` (also from an exact cardinality): a class that
  must have more than `k` successors there is empty. It adds up the successors that minimum
  cardinalities and existentials give in classes that are known to be disjoint. This finds nine empty
  classes in Uberon with `RUSTDL_SAT_UNION=1`. `RUSTDL_SAT_DISTINCT_MIN=0` turns it off, with
  the counting that was there before. Data properties are left out. If the counting stops at a
  bound, a note and the new `saturation_count_cuts` of the JSON outputs say so.
- One cardinality or one functional property anywhere made the saturation engine join role chains
  the slow way in the whole ontology: with 400 levels, 12 seconds instead of one. It no longer does.
- `prove` shows the axioms behind an entailment if its step proof has a step that it cannot derive.
  Before, it showed the proof with the gap, marked `(unproved)`. If the search for them gives up, it still does.
- The saturation engine gives a class in a union what all members of the union have in common:
  `C ⊑ D₁ ⊔ D₂`, `D₁ ⊑ E`, `D₂ ⊑ E` gives `C ⊑ E`, also for `E` such as `∃R.F` where an axiom asks for
  it. Members that are known to be empty do not count. A union with a member that is not a
  named class is still left to the other engines.
- The saturation engine reads `DisjointUnion(A B C)`: `B ⊑ A`, `C ⊑ A`, that `B` and `C` are disjoint, and
  that all of `A` is in one of them. Before, only the other engines did, so
  `--saturation-only` left these out. Members that are not named classes are still left to the others.
- `classify` no longer leaves out what a complement in a `DisjointUnion` says because another member is
  `owl:Nothing`: with `DisjointUnion(A owl:Nothing ObjectComplementOf(C))` and `C ⊑ A`, every class is
  below `A`. The members that are neither named classes nor `∃` have two places per ontology in the
  hypertableau, and `owl:Nothing` took them. The same holds for `DisjointClasses`.
- `classify` finds the superclasses of `C ≡ D₁ ⊔ D₂` also if one of the `Dᵢ` is empty: its quick check
  for these asked for a superclass of both. If both are empty, it reports `C` as empty.
- With `RUSTDL_SAT_INVERSE=1`, `E ⊓ F ⊑ ∀R.D` is used as `E ⊑ ∀R.D` is.
- RDF/XML: a definition in the OWL 1 style (`:P owl:intersectionOf ( :A :B )`, and `owl:unionOf`,
  `owl:oneOf`, `owl:complementOf`) is also read if `:P` is an `rdfs:Class` or has no type. Before,
  it was dropped and counted in `dropped`, as it still is if the file also uses `:P` as a datatype or a
  property or, if `:P` has no type as a class, as an individual, or if an operand is not a class (for
  `owl:oneOf`, not an individual) or the list is malformed (#775).
- RDF/XML: `:P owl:equivalentClass :Q`, where `:P` is an `rdfs:Class` or has no type, no longer
  makes the file fail to load. It is read under the same conditions, if something says that one of the two is a class, and
  otherwise counted in `dropped` (#775).
- RDF/XML: a file cut off between two elements, or without a root element, is now an error. It
  was read as a complete, smaller ontology, with nothing in `dropped` (#775).
- RDF/XML: many expressions that share a malformed list no longer take quadratic time (#775).
- `classify` no longer misses superclasses of a class that needs several values of a data
  property, where they follow from counting the values of a data range. It asked the main
  tableau for the class but went on to discard candidate superclasses by the hypertableau's
  model, which does not count data values.
- `property-values`, `realize --properties` and Python's `materialize_*` no longer list edges of the
  internal helper roles (`urn:rustdl-aux-role:…`) that a chain of three or more properties is split into.
- `consistent` and `classify` find inconsistencies, and `realize` finds types, that travel
  from individual to individual through an inverse or symmetric role. The hypertableau did
  not retry a rule when the class it needs arrived at a neighbour on the other side of a
  stored edge, or two edges away, and took its incomplete model as an answer without a
  sign (#902).
- `classify` no longer lists every pair of classes that force different individuals on a
  functional role. The pairs were quadratic in those classes: 141.6 million on
  `ore_ont_10621` and `ore_ont_11270`, which ran out of memory at 8 GB. The hypertableau
  now looks a pair up by role and value, with the same meaning.
- `classify --pair-timeout-ms 0` now removes the time limit from every probe. The
  defined-superclass sweep and the same-tier pass kept a 200 ms limit, so a busy
  machine could report `incomplete: true` with "hit the 0 ms per-pair timeout".
  The library (`None`) and Python defaults are unchanged.
- Mark the classes that require an empty filler as empty whichever engine proved
  the filler empty, also when the two complex-disjointness runs are merged. This
  finds classes that classification missed before, on a busy machine with
  `incomplete: false` (#836).
- Find empty classes when an inverse rule starts at a blocked witness or
  returns to two differently labelled targets through the same role (#876).
- Find empty classes when blocking hides a nested witness needed by an
  inverse rule, a disjunction, a parent label or a longer return path (#876).
- Preserve local witnesses when a joint rule follows one extra edge on the
  trigger or the return path to prove a class empty (#876).
- Before retrying with weaker blocking guards at the parent scan limit, check
  whether a maximum already has too many provably distinct successors. This
  prevents classification from silently missing empty classes (#880).
- Check joint rules that constrain another node before blocking and prioritize
  generators that can impose a maximum on a predecessor path (#876, #880).
- Before accepting a completed branch, recheck skipped generators that can deliver
  a parent class or maximum. If rechecking wakes work and stalls the search,
  retry the original blocking guards without late rechecks to recover missed
  subsumptions. If a parent check times out during shallow search, let the
  full search run. Report incomplete when Sat follows a parent timeout or
  an exhausted recheck allowance, or when only one of fallback and required
  replay returns Sat (#877).
- Fixed missed subsumptions, empty classes and inconsistencies when reflexivity
  or a functional role follows through multiple inverse property declarations (#883).
- Nested `ObjectExactCardinality` no longer doubles time and memory with every level when an
  ontology is loaded, classified or checked: 22 levels took 43 CPU-seconds and 5 GB, and 300 now
  take a fraction of a second. The search order can change on such ontologies, and with it the
  time, in both directions. Each level's filler is processed once instead of once for each of its two
  bounds. A converted axiom that is written back, as in `prove --json`, shows an exact
  cardinality as one again, not as an intersection of a minimum and a maximum; with a further
  conjunct on each level that text still doubles (`nonsimple-encode`) (#900).
- Wrong answers for data properties next to an axiom that limits the individuals (#915). An axiom about
  `owl:Thing`, such as `owl:Thing ⊑ {a}`, was also applied to the values of data properties, as if a
  literal were an individual. A class with two different values was then unsatisfiable, and
  an individual with two different values made the ontology inconsistent. `sat`, `subclass`, `classify`,
  `consistent` and `realize` were all affected, by default. It took a nominal or another axiom that
  bounds the number of individuals. Ranges, facets, counts, functional and disjoint data
  properties act on values as before.

### Performance
- Saturation is faster on ontologies with many role-chain, transitive-role or
  conjunction consequences or tens of thousands of classes, and uses less memory
  for its facts and class rows. The set of derived facts is unchanged.
- The saturation engine is faster on a union of many disjoint classes (2,000 of them took
  54 CPU-seconds and take 3) and on unions nested in unions (200 levels took 11 and take 1). A union no longer turns off its faster order for role chains,
  unless the ontology also has `∀` restrictions that the engine compares.
- After a parent-driven scan stall, give each remaining disjunct up to 1,024 steps
  to find an independent contradiction before the wedge retries (#868).
- `classify` is much faster on ontologies with many thousands of classes outside the EL
  fragment: it no longer tests class by class the pairs that a class's model already rules
  out. Seven ORE files that took 78 to 180 CPU-seconds now take 6 to 41.
- Main-tableau probes reuse a copy of the concept table instead of copying it for every
  probe, which saves about 30% CPU on ontologies with many small probes.

## [0.8.3] — 2026-12-25

Finds more: missing subsumptions, unsatisfiable classes and inconsistencies, many of them from
a comparison over the ontoexplorer catalogue (#775). Files that repeat a class in a disjointness
axiom, or declare a property as both annotation and data property, now lose the completeness
guarantee. For Rust callers: `ClassificationStats` and `CollapsedOperands` have new public
fields, so code that builds them field by field needs a small change.

### Added
- Rust, `classify --json` and Python report `recovered_wedge_timeouts`, the number of pairs
  the main tableau decided after the wedge ran out of time. On such inputs the result can
  vary with timing. This diagnostic leaves completeness flags unchanged (#872).

### Fixed
- Recover named domains and ranges from required property paths when the signed
  role hierarchy exceeds the classification limit (#775).
- RDF/XML input that declares a property as both an annotation and a data property is now
  reported in `dropped`, and `classify` withholds its completeness guarantee. Literal values of
  such a property are read as annotations; since 0.8.1 this could silently hide an
  inconsistency (#775, #862).
- `classify` finds the missing subsumptions between classes that are each equivalent to a
  single individual: if `{b} ⊑ {a}`, the two are equal (#775, #863).
- `rdf:XMLLiteral` values are recognised as distinct from text and the XML Schema types, so a
  plain or language-tagged value outside an `rdf:XMLLiteral` range is a contradiction (#775, #864).
- The union of `xsd:dateTime` and `xsd:dateTimeStamp` is read as `xsd:dateTime` instead of
  being dropped (#775, #865).
- A class that needs an `owl:rational` value of a property whose range lists only strings is
  now unsatisfiable (#775, #866).
- `classify` no longer guarantees completeness when a `DisjointClasses` or `DisjointUnion`
  axiom repeats a class. The operands are still read as a set (#538), but some reasoners read
  the repeat as making that class empty. `collapsed_operands.class_disjointness` counts these
  axioms (#775, #867).
- `classify` and `consistent` find more unsatisfiable classes and inconsistent ontologies at the
  defaults: a node is no longer reused when its parent has obligations that the parent of
  the node it is compared with lacks (#661, #839). This check has its own limit and its own
  place in the fallback after a stall, and classes that require a class it finds
  unsatisfiable are reported too.
- Preserve extra assertions on RDF/XML list cells. Count unmapped statements
  in `dropped` and withhold the completeness guarantee (#853).
- `classify` and `consistent` no longer reuse a blocking node whose ancestors lack a
  guard that a clash rule on a linear role path needs, so they find more unsatisfiable
  classes and inconsistent ontologies at the defaults (#661, #836). Where that
  check contributed to a result, `classify` also reports a class as unsatisfiable when it
  requires a filler, or one conjunct of a filler, that is unsatisfiable.
  Every probe that a guard can stall, including the shared `ABox` base and the
  derived-equality and `realize` witness probes, falls back to the previous blocking rules.
  No such retry runs past the overall limit (`--global-timeout-ms`, or a bounded query's own).
- Infer common types for enumerated individuals from asserted property
  domains and ranges, including inverse assertions (#775).

## [0.8.2] — 2026-12-25

Correctness fixes, mostly in reading OWL/XML and RDF/XML. Two changes to be aware of:
OWL/XML input that is not well-formed XML is now an error, and single `sat` and `subclass`
queries can be much slower on some ontologies with property chains (#840).

### Fixed
- Recover logical RDF/XML assertions on the ontology IRI that the parser
  read as annotations. Count unresolved candidates in `dropped` and withhold
  the completeness guarantee (#853).
- Recover shared OWL lists in RDF/XML. Partial reads still load. Parser-reported
  unmapped triples and structures appear in `dropped`, trigger warnings and prevent
  a completeness guarantee (#843).
- OWL/XML readers append relative prefix namespaces to the `xml:base` in scope
  before expanding abbreviated IRIs. This keeps class and property references
  aligned with their full IRIs (#854).
- OWL/XML abbreviated IRIs with Unicode prefixes now refer to the declared
  namespace. A prefix such as `éa` could previously select `é`, changing
  entailments or consistency. A single `é` could cause a panic (#851).
- Preserve absolute OWL/XML IRIs when their scheme matches a declared prefix.
  For example, declaring a prefix named `urn` could redirect axioms about
  `urn:example:A` to a different entity and produce false inconsistency (#849).
- Apply nested `xml:base` declarations in OWL/XML before assigning class and
  property IRIs. Previously a local axiom could apply to a different entity,
  causing both false and missed unsatisfiability even in certified EL results (#847).
  Relative references are appended to the base in scope as they already were to
  the root base, following the OWL API: under `http://ex.org/o`, `u/A` is
  `http://ex.org/ou/A`. A relative inner `xml:base` is resolved against its parent.
- OWL/XML: `owl:`, `rdf:`, `rdfs:` and `xsd:` need no `Prefix` declaration in
  abbreviated IRIs. `owl:Nothing` used to be read as an ordinary class.
  `<IRI></IRI>`, which the OWL API writes for an IRI equal to the base, is
  accepted, whitespace around the text of `<IRI>` is ignored, and nested DTD
  entities are expanded.
- OWL/XML input must now be well-formed XML. Duplicate attributes, undeclared
  namespace prefixes, `--` in comments, control characters and text after the root
  element are errors. Some used to be ignored.
- OWL/XML: DTD entities and character references now have the same meaning
  everywhere. A declaration inside a comment could redefine `&amp;` and so change
  an IRI, and elements whose namespace was written with a reference were skipped
  without a warning. Entities may hold only text. DTD features that would be read
  wrongly are errors that name the feature, such as markup in an entity and attribute
  defaults. So is a document that expands to more than 64 MiB and 100 times its size;
  see `docs/known-limitations/owl-xml-base-rule.md`.
- OWL/XML: without an `xml:base`, `datatypeIRI="#T"` is appended to the ontology IRI
  like other references, even if the document declares a default prefix.
  `a/b:c` is appended to the default namespace, as `a/b` was.
- Chain-derived property ranges no longer cause silent misses in `classify`, `sat`,
  `subclass` and `explain`. When the last role lacks a required range, the reasoner
  consults the tableau and withholds the EL completeness guarantee (#840).
  Composed chains whose last roles cover every required range can now qualify
  for pure EL. On inputs that lose certification, individual queries can become
  much slower. By default `sat` and `subclass` have no time limit.
- `DisjointUnion` now enforces coverage of the domain for `owl:Thing` and
  emptiness of every member for `owl:Nothing`, including when duplicate
  operands collapse to a single member.
- `classify` and `consistent` retry stalled probes with the previous blocking rules
  and a fresh budget when the joint parent guard refused a block (#842).
- Disconnected property chains no longer consume the encoder’s state budget.
  This lets default `classify` find empty classes and `consistent` detect inconsistent
  assertions previously missed after fallback (#674, #835).
- `classify` finds more unsatisfiable classes at the defaults: those where two copied children
  together break a maximum of one, or complete a disjointness at their parent (#661, #837). This
  includes the five variants of #765 listed as known misses in 0.8.1.

### Performance
- Building the EL rules no longer scans every universal restriction for each subclass axiom
  (#674, #832).

## [0.8.1] — 2026-12-24

Compared with 0.8.0 on the 1,920-file ORE sample: the same 1,770 files finish, with the same
answers apart from run-to-run variation on one time-limited file (`ore_ont_1509`). Total CPU is
about 2% lower; galen takes about 9 s instead of 12 s.

### Breaking
- **`owl_dl_reasoner::ClassificationStats` gained the public fields `wedge_rechecked`,
  `wedge_changed` and `wedge_undecided`** (#827). A struct literal without
  `..Default::default()` no longer compiles.

### Added
- **`RUSTDL_WEDGE_RECHECK_FLAGGED=1`, an optional recheck for `classify` (#754, #765, off by
  default).** It validates the wedge's satisfiable class answers and decides each flagged class
  again on the main tableau. This finds the remaining known unsatisfiable classes of #754 and
  #765. `RUSTDL_WEDGE_RECHECK_MS` sets the time limit per class (default 50, 0 for none). A
  recheck that runs out of time keeps the old answer and sets `incomplete`. A class that needs
  an instance of a class found empty is reported empty too (#829). The recheck does not find
  missed subsumptions between satisfiable classes. See
  `docs/known-limitations/wedge-trusted-sat-not-validated.md`.

### Changed
- `RUSTDL_WEDGE_BLOCK_VALIDATE=1` shares its clause index between probes and costs much less on
  large ontologies, with the same verdicts (#754, #765).
- **The wedge's parent-label guard is on by default (#754, #661).** `classify` now finds the
  unsatisfiable classes of the stacked and late-delivery shapes that it used to miss with
  only the generic trusted-`Sat` signals. On the 1,920-file ORE sample, all 1,768 files that
  finish with the guard on and off have identical answers, and total CPU is 2.4% lower. galen
  classifies faster, completes, and gains `Femur ⊑ BodySpace`. A few inputs are slower, the
  worst about 1.8 times (`ore_ont_6020`; `ore_ont_9890` 1.6 times), and a few time-limited files
  such as `ore_ont_8460` now report `incomplete` with the same answers.
  `RUSTDL_WEDGE_EQUAL_PARENT_LABELS=0` restores the old behaviour. Known gaps are in `docs/known-limitations/wedge-stacked-delivery.md`.

### Fixed
- When role-chain encoding exceeds its state or output cap, the tableau
  checks incoming chain prefixes before reusing a node. This corrects false
  satisfiability answers on the `lp3` fallbacks (#674). The classification
  wedge is unchanged.
- On the same fallback, the tableau also checks right- and middle-nested chain prefixes (#823)
  and restrictions on the source of a chain edge (#830). `sat`, `subclass` and `explain` no
  longer give false satisfiability answers on those shapes. Rarer shapes are still missed and
  keep their warning (#674).
- Classification also checks inherited witness requirements, directed
  subproperty paths, inverse ranges and typed return edges when proving
  a common maximum of one (#765).
- The parent-label guard now finds disjunctive returns
  triggered on either endpoint or later in a conjunction. It also checks
  inverse witnesses bounded by a shared super-role (#754, #661).
- With the parent-label guard enabled, repeated failed blocking
  scans can now yield `Stalled` before recursive generation exhausts the
  event budget (#808). Both reported classifications finish with unbounded
  timeouts.
- The parent-label guard (`RUSTDL_WEDGE_EQUAL_PARENT_LABELS`) now covers the four reviewed
  rewrites of the return rule in stacked deliveries (#754, #661).

### Performance
- Under `incremental --jsonl --reuse-syntax`, skip scanning unchanged
  Functional Syntax blocks after an exact byte comparison (#777).

## [0.8.0] — 2026-12-22

### Breaking
- **`owl_dl_reasoner::ProveFlags` gained the public field `unencoded_chain_block_sats` and is
  now `#[non_exhaustive]`** (#674), as `InstanceFlags` is. Code outside the crate can no longer
  build it with a struct literal (start from `ProveFlags::default()` and set fields) or
  destructure it exhaustively.
- **`owl_dl_reasoner::ClassificationStats` gained the public field
  `wedge_block_flagged_sat_classes`** (#661: the classes classify answered satisfiable from a
  wedge `Sat` whose exit `RUSTDL_WEDGE_BLOCK_VALIDATE=1` flagged; empty with the flag off). A
  struct literal without `..Default::default()` no longer compiles.
- **`owl_dl_reasoner::Diagnosis` gained the public fields `completeness_guaranteed`,
  `trusted_sat_refutations` and `unencoded_chain_block_sats`** (#752); a struct literal or an
  exhaustive destructuring pattern no longer compiles. New `Diagnosis::unsat_list_may_be_incomplete()`
  and `ClassificationStats::trusted_sat_refutations()` (the `classify --json` field's sum).
- **Python: the native tuple of `diagnose` ends with `unsat_list_may_be_incomplete`,
  `trusted_sat_refutations` and `unencoded_chain_block_sats`** (#752). The public wrapper is
  unchanged; it warns on the first.
- **`rustdl diagnose`'s text output changes format** (#752). When the ontology is consistent and
  the unsatisfiable-class list is not guaranteed complete, a new line `# completeness: NOT
  guaranteed, unsatisfiable classes may be missing (trusted-Sat refutations: N,
  unencoded-chain block Sats: M)` follows `# consistency:`. With no unsatisfiable class found,
  the line then reads `# no unsatisfiable class found (not guaranteed complete)` instead of
  `# coherent: no unsatisfiable classes`. A script that parses either line needs updating.

- **`owl_dl_datatypes::CardRange` gained the variant `Real`** (#774: a bare `owl:real` range, so
  that it takes part in the datatype-family checks). `CardRange` is not `#[non_exhaustive]`, so
  an exhaustive `match` outside the crate no longer compiles. `CardRange::integer_point()` is new
  (#790).
- **`owl_dl_tableau::SearchStats` gained the public fields `nominal_parent_scan_skips`
  (#680 N2′), `refire_done` and `refire_skipped` (#754).** A struct literal without
  `..Default::default()` no longer compiles.
- **`owl_dl_core::locality`: `definitely_disjoint` is renamed `in_different_components`**
  (#785), on the partition type of the class-only locality extractor. The old name claimed
  non-subsumption, which the partition cannot show (`A ⊑ ∃r.⊤` and `∃r.⊤ ⊑ B` entail `A ⊑ B`
  across two components). Only the name and docs change; the repository has no production caller.
- **New dependency:** `roxmltree` 0.21 (MIT/Apache-2.0) in `owl-dl-core`, for the XML-literal
  comparison of #774. Not an API change; noted for packagers and `cargo-deny` users.

### Added
- **`RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1` (new, default off) tightens the wedge's pair blocking
  (#794, refs #754, #661).** Equal child labels then require equal parents, and a block is
  refused when a surplus blocker label would imply a missing fact on the parent through the
  generating edge. It covers direct one-class, one-role Horn bodies and a class head on the
  opposite endpoint; more complex clauses are outside the guard. With it on, the
  stacked-delivery fixtures (`late1` and variants) change their answers. Off, the output is
  main's. **Known limits:** equivalent disjunctive rewrites can still miss `P`, `PM`, `Q`, `X`
  (the follow-up #807 is still open), and two soundness-net fixtures do not finish with the
  guard on (#808). Do not turn it on in production.
- `rustdl consistent --require-regular` checks the HKS role-chain regularity condition before
  reasoning (#776). A cycle is a structural error on stderr and no consistency verdict is
  printed; the default command is unchanged. It checks regularity only, not the wider OWL 2 DL
  profile.
- **`xsd:dateTime` midnight rollover, fractional seconds and offset-aware restrictions are
  handled (#773, fixes #768).** `24:00:00` rolls to the next day, fractional digits are kept
  exactly, absent time zone is distinct from UTC, and facets compare with the ±14-hour rule.
  Both W3C inputs of #768 now give `inconsistent` with nothing dropped. Zoned or fractional
  `DataOneOf` enumerations and qualified cardinalities stay outside it. The `q/dt_24` fixture's
  recorded `HermiT` closure is kept as a documented discrepancy.
- **Five W3C consistency cases for data keys, numeric values and XML literals now give
  `inconsistent` (#774, fixes #769).** Single data-property keys on `owl:Thing` in
  assertion-only ontologies derive equality; `owl:real` with infinity points and the IEEE and
  exact numeric buckets; terminating rational enumerations (a non-terminating value or
  whitespace inside a rational literal is reported as unsupported); and XML literals compared
  with `roxmltree` (unqualified names and optional `xml:*` attributes; general namespaces,
  comments and CDATA stay unsupported and are reported).
- Protégé users can opt into persistent class hierarchy updates with
  `-Drustdl.incremental=true` (#777). The default remains off.
- Experimental `rustdl incremental --jsonl --reuse-syntax` (#777) can reuse
  unchanged Functional Syntax blocks across full snapshots. Disabled by
  default. `ElSession::source()` exposes the committed annotated source
  by shared reference for exact edit checks.
- Experimental `rustdl incremental --jsonl` (#777) keeps a classification
  session alive across revision-checked edits. It accepts flattened OWL
  Functional Syntax and returns snapshots, taxonomy patches and reuse statistics.
- Rust callers can opt into the experimental, unstable
  `owl_dl_reasoner::session::ElSession` API (#777).
  `apply` can reclassify affected modules on mixed edits, including eligible
  subclass, equivalence and named disjointness removals. Bases eligible
  for batch conversion also support local additions and removals of named
  role inclusions, binary chains and transitivity on ordinary named roles.
  `replace` accepts a complete snapshot. Periodic locality index compaction now reclaims
  retired symbols and type history without reclassifying the ontology.
  Other logical removals and unsafe edits still trigger fresh classification.
  `revision()`, `last_receipt()` and `taxonomy(base)` expose session-local
  revisions, reuse counts and changed superclass rows. Missing or stale
  bases return a full snapshot. Failed edits preserve the last receipt.
  Clients recompute equivalence groups and direct parents from the patched rows.
  Eligible additions now convert only the new batch, retaining whole-revision
  conversion for bases with cross-axiom dependencies outside the supported subset.
- **Default change: `prove`, `instance`, `instances` and `instances-expr` (and Python's
  `is_instance_of`, `instances_of`, `class_expression_instances`) take the #719 per-query
  state-cap retry (#674)**, as `sat` and `subclass` do. On `cap_lp3` plus `Q(i)` (inconsistent, `HermiT`) they
  answered "no" / nothing, and `prove P ⊑ ⊥` `entailed: false`, where `consistent` said
  inconsistent; now they agree. In the ORE pool this changes the analysis on the six files the
  retry rescues only (`ore_ont_1066`, `3794`, `7646`, `11196`, `11553`, `15695`).
  - **Cost:** on `ore_ont_1066`, `instances` takes 43 → 58 CPU-s and peak RSS rises 0.47 →
    1.38 GB. One `prove` there that answered within a 60 s cap now passes it (it answers in
    63 CPU-s).
  - **Bounds:** the automata the retry keeps for unread roles are now capped together. There
    is no memory guard: the memory goes to the encoded ontology, not the automata.
  - **Off switch:** `RUSTDL_NONSIMPLE_STATE_CAP_RETRY=0` (new, default on) turns the retry off
    on every surface, `sat` and `subclass` included.
  - `instances-expr --json` gains `unencoded_chain_block_sats` (the per-call count).
  - See `docs/known-limitations/tableau-blocking-outside-regime.md`.
- `rustdl verify-el --max-rounds N` overrides the model construction round limit. Reaching the limit returns `unresolved` (exit 3). The default remains 8 rounds (#781).
- **A per-query answer that rested on an unencoded-chain block is now flagged per call (#674).**
  #712 counted, process-wide, the main-tableau `Sat`s that rested on a pair block where the
  #671 encoding of role chains fell back; only the CLI's stderr note and `sat-expr` /
  `subclass-expr --json` showed it per query. Now:
  - library: `QueryStats::unencoded_chain_block_sats` (the `_with_stats` functions),
    `ProveFlags::unencoded_chain_block_sats` (`prove_entailment_rcstr_reporting`),
    `InstanceFlags::unencoded_chain_block_sats` (`is_instance_of_reporting[_internal]`,
    `instances_of_reporting[_internal]`), and `CeVerdict::unencoded_chain_block_sats()` /
    `CeInstances::unencoded_chain_block_sats()`, each a delta of the global counter around the
    call (a concurrent query on another thread can add to it). `completeness_guaranteed` is
    unchanged: it is already `false` wherever the tableau ran;
  - Python: every per-query function (24, all but `classify`, `classify_bytes`,
    `materialize_inferred_subclass_axioms`, `diagnose`, `justify`, `justify_all`, `repair` and
    `conversion_notes`) emits `CompletenessNotGuaranteedWarning` (naming #712) when the call
    added to `rustdl.unencoded_chain_block_sats()`;
  - `prove --json`: a new `unencoded_chain_block_sats` field.
  On `sc_lp3` (a state-cap fallback the retry does not rescue) `is_class_satisfiable(P)` reads
  satisfiable (`HermiT`: unsat); it used to reach a library or Python caller with every flag clean.
- **`xsd:dateTimeStamp` is reasoned with (#760).** It is in the OWL 2 datatype map (§4.7) and
  was dropped as `unsupported data range`. Now the bare type is one key `S`, a facet restriction
  is `S ⊓ dateTime[facets]`, and `S ⊑ xsd:dateTime`. `S` is disjoint from the other datatype
  families (the reporter's `dateTimeStamp` + `integer` range now makes `C` unsatisfiable), from
  timezone-less enumerations and literals, and from every timezone-less range at most 28h wide
  (XML Schema's ±14h order; `HermiT` agrees at 28h and 28h + 1s). A combination of ranges it
  does not decide is recorded in `dropped` as `xsd:dateTimeStamp: approximated (combinations of
  bounded dateTime ranges)`. A `dateTimeStamp` literal always has a timezone and is dropped and
  reported, as a timezoned `xsd:dateTime` literal is. `docs/datatype-coverage.md` lists every
  datatype's behaviour.
- **`RUSTDL_WEDGE_REFIRE_ALL=1` (default off): the wedge re-fires a generation it skipped at a
  blocked node, on every pool (#754).** The wedge skips an `∃`/`≥` at a node blocked when it
  fires, and recorded the skip for #376's re-fire only on pools with nominals. A node unblocked
  later (its labels, or its parent's, grew past its blocker) was never expanded, so the wedge's
  `Sat` could rest on a graph that is not a model, and classify trusted it: on `late1` and four
  variants, `P`, `PM`, `Q`, `X` come out satisfiable (`HermiT`: unsat). With the flag on they
  match `HermiT`. Off, the output is main's, byte for byte on the fixtures and in content on
  `galen`. On, `galen` keeps its answers; its CPU after the wake-up below was widened is
  about +2% against flag-off (#778; see Performance). A woken
  node gets every event incident to it (creation, labels, edges both ways); no fixture needs
  more than its labels. The flag does nothing with `RUSTDL_RESEED_VERIFY=0` or the non-incremental
  fixpoint. The default flip waits for the 1,920-file sweep and the
  MISSED net.
- **`RUSTDL_WEDGE_BLOCK_VALIDATE=1`, a diagnostic check of the wedge's pair blocks (#661, default
  off).** At every top-level hypertableau `Sat` it checks locally whether the graph's blocks unravel
  into a model, and `classify --json`/`consistent --json` gain `wedge_block_validation` (`sat_exits`,
  `validated`, `invalid`, `unvalidatable`, `truncated`, `not_star_exits`, `back_readable_exits`;
  on `classify`, `flagged_sat_classes`: the classes answered satisfiable from a flagged exit). Off,
  the output is main's. On, it decides nothing, but its cost can move a deadline cut on a
  budget-truncated input: with the completeness half below, about +41% CPU on `galen` and
  +70% on `ore_ont_1734` (single-threaded, median of 3); `ore_ont_12698` (3.4x with the block rules
  alone) is not re-measured. On every known wrong answer
  of this kind (32 fixtures), each wrongly satisfiable class is listed in `flagged_sat_classes`, and
  `gp4_abox`'s wrong `consistent` rests on an exit counted unvalidatable. The check also
  re-matches every clause at every node of the unravelling, at every exit, since the wedge can
  end with a node it never expanded (`late1`: a node blocked when its `∃` fired, unblocked
  later; with the #671 encoding the graph holds no block and every exit had read
  `validated`). It walks the unravelling (a blocker can sit under another blocked node; a
  merged node's children are the survivor's), and a failing head atom that reads a copy's own
  neighbourhood makes the exit unvalidatable.
  With both halves, `galen` takes 15.8 s against 11.2 s off, and `ore_ont_1734` 47.1 s against
  27.8 s (#751's check alone: 13.6 s and 39.2 s). Neither file gains an invalid exit. See
  `docs/known-limitations/wedge-trusted-sat-not-validated.md`.
- **`owl_dl_verify::conversion_gaps`** (#744): the reasons, read off a converted ontology,
  why a model of it may not be a model of its source: `AxiomsDroppedAtConversion`,
  `UniversalRoleReadAsOrdinary` and `DataKeyNeedsCaseSplit`.

### Changed
Default behaviour that differs from 0.7.0, each with its switch:
- **State-cap retry for `prove` and the instance commands** (#791): on by default; see its
  entry under Added. `RUSTDL_NONSIMPLE_STATE_CAP_RETRY=0` turns it off on every surface.
- **Integer enumeration clash (#772, #790; fixes #767).** Integer `DataOneOf` restrictions
  and exclusions (universal, existential and negated) are now checked together on each witness, with their
  dependencies kept for backtracking, and cases the pairwise reasoning cannot settle go to the
  tableau. A witness constrained to `{2,3}` and `{3,4}` can only be `3`; excluding `3` by a
  decimal singleton alias (`"3.0"^^xsd:decimal`) or a negative assertion now clashes. Both W3C
  inputs of #767 give `inconsistent`. `classify` covers unsatisfiable classes and
  inconsistency; it can still omit a subsumption between satisfiable classes that
  `is_subclass_of` proves. General datatype case splitting stays open (#589).
  `RUSTDL_INTEGER_ENUM_CLASH=0` disables the check and the routing.
- **w0724/w0760 functional self-loop inference (#765).** Default `classify` now finds the
  unsatisfiable classes of the reported witnesses and their rewrites (`A`, `B`, `E` on w0724;
  `E` on w0760), as `sat` and `HermiT` do. Three parts. #770: a matching inverse existential
  forces the predecessor's class when `D ⊑ Self(r)` and `r` is functional. #804 and #809: self
  facts propagate down unary subclass and up simple role inclusions, and an unqualified
  maximum of one, a qualified minimum of one, a told subclass or sub-role loop, and a
  maximum scoped to the witness class (or its domain premise, when that class guarantees the
  outgoing edge) are recognised; #809 covers the scoped cases. **No switch**: the inference is
  in clausification. It is a sufficient condition, not all w0724 equivalents. See Known issues.
- **Folded-sibling blocker guard (#788).** The wedge rejects a sibling already merged into
  its parent as the blocker of a distinct witness, which recovers the unsatisfiable class in
  four w0760 rewrites. `RUSTDL_WEDGE_FOLDED_SIBLING=0` disables it.
- **Universal role in locality modules (#786).** `owl:topObjectProperty` and its inverse
  keep their fixed interpretation in bottom-locality modules, so `∃U.C ⊑ D` stays in a module
  seeded with `C` and `D`. Modules, and the signature expansion behind them, can grow, and
  `justify --all` finds the justifications that go through the universal role (17 of 24 review
  canaries were silently missed). No switch.

### Known issues
- **#808: with `RUSTDL_WEDGE_EQUAL_PARENT_LABELS=1` (#794, default off), `classify` does not
  finish on `g363n-case-00292` and `g363u-case-00604`** (a 120 s timeout in the soundness net).
  Whether it is non-termination or a slow run is open. The default is unaffected; this blocks
  turning the guard on by default. Draft PRs #807 and #810 are not part of this release.
- **#765: only the reported witnesses and their listed rewrites are fixed.** Equivalent
  rewrites of w0724/w0760 outside the sufficient conditions above can still be missed
  by default `classify`, always with `completeness_guaranteed: false`; `sat` and `HermiT` answer.
- **#754: the stacked late-delivery miss stays open** (`P`, `PM`, `Q`, `X` read satisfiable;
  `HermiT`: unsat). #789 traced it to subset blocking, not a missed re-fire, so
  `RUSTDL_WEDGE_REFIRE_ALL` does not repair it. It is signalled, not certified.
- **#777 is experimental.** `ElSession`, `rustdl incremental` and Protégé's
  `-Drustdl.incremental` have no stability promise. Edits outside the supported subset rebuild.
- **#661 (classify half): the wedge's trusted `Sat` is not validated as a model.** This includes
  equality blocks when a clause body reaches past the parent (`gp4a`), which #708's consistency
  check does not re-decide (`gp4_abox` reads `consistent: true` with
  `relies_on_trusted_consistency`, inconsistent per `HermiT`). New entry
  `docs/known-limitations/wedge-trusted-sat-not-validated.md`, corrected field docs for
  `trusted_sat_refutations` and `relies_on_trusted_consistency`, and `#[ignore]`d `HermiT`
  sentinels in `wedge_block_validation_cli.rs` (`im1`, `joint_le`, `joint_cl`, `d2`, `eb2`,
  `gp4a`, `gp4b`, `gp4_abox`), with their controls. No behaviour change.
- **#674: the fallbacks #719's per-query retry does not rescue still give a counted wrong `sat`.**
  `sc_lp3` (the minimised automata still hit the state cap) and `oc_lp3` (`output_cap`, which
  is not retried; `nonsimple-report` still says `encodable=yes`) read `P` and `Q` satisfiable on
  `sat-expr`, with `unencoded_chain_block_sats: 1` (`HermiT`: `P`, `Q`, `X` unsat); `classify`
  misses them with only `completeness_guaranteed: false` and `trusted_sat_refutations` set.
  Pinned as known misses in `tableau_parent_eq_cli.rs` with an `#[ignore]`d `HermiT` sentinel;
  `docs/known-limitations/tableau-blocking-outside-regime.md` now lists the state cap's three
  triggers, the per-surface signals, the retry's scope, `realize`'s and `instances`' answers on
  `cap_lp3_abox`, and why the 3 pool files on `output_cap` (`ore_ont_1194`, `2738`, `2874`) do
  not fund extending the retry.

### Fixed
- **Nested Rust classifications preserve their consistency signals (#792).**
  When a Rayon worker runs another classification while waiting, the outer
  call keeps its own incomplete and trusted-wedge flags. D′ cleanup on a worker
  also avoids waiting for queued sibling jobs that need a lock the caller holds.
- **`classify` and `realize` no longer panic when the worker pool does not fit an
  address-space limit (#775).** The reasoner set up rayon's global pool (one worker per CPU,
  32 MiB stack each) and ignored a failure. Under `ulimit -v` / `RLIMIT_AS` on a many-core host
  the workers did not fit, rayon allows only one attempt at its global pool, and the first
  parallel loop panicked with "The global thread pool has not been initialized": the CLI exited
  101, and Python raised `PanicException` for that call and every later one in the process. The
  reasoner now runs its parallel loops on a private pool. If that pool cannot be built, the
  workers the failed attempt started are joined first, and it is retried with a quarter fewer
  threads at a time down to one; the first count that fits is traded for half of it, to
  leave the reasoning room. Then it tries one thread with a stack halved down to 2 MiB. Near
  the limit those smaller-stack rungs are reached even where one 32 MiB thread would fit
  (at `ulimit -v` 90–100 MB the pool lands on 8–16 MiB stacks). A line on stderr says what it runs
  with. If not even that builds, the loops run sequentially
  on the calling thread. When the pool builds at the first attempt, the thread count
  (`RAYON_NUM_THREADS`, else one per CPU) and the stack size are as before. This removes the
  panic, not every failure near the limit: with little address space left a process can
  still abort in an ordinary allocation (exit 134, seen at 81–85 MB), because of glibc's
  per-thread malloc arenas; `MALLOC_ARENA_MAX=1` avoids that.
  **Embedders:** a call from a thread outside rayon runs rustdl's loops on rustdl's own pool,
  not on rayon's global pool, so a global pool an embedding application configured
  (`build_global`, its thread count or stack size) is no longer used for such calls;
  `RAYON_NUM_THREADS` still sets rustdl's thread count. A call made from inside a rayon pool
  (`install`, `par_iter`, `join`) still runs its loops on that pool, with that pool's stack
  size, as before. `realize`'s parallel loops ran on the global pool, which had the 32 MiB
  stack only if a classify call had set it up first; called from outside rayon, they now
  run on the reasoner's pool.
- **Empty intervals between adjacent OWL `float` and `double` values are detected (#771,
  fixes #766).** A float strictly between `0` and the smallest positive subnormal was accepted;
  conversion now maps such restrictions to bottom, including after folding
  `DataIntersectionOf`. W3C consistency matches go 253 → 254 of 266 (`Datatype-Float-Discrete-001`).
  `NaN` and infinite facet bounds stay unsupported and are reported as dropped.
- **Axioms using `xsd:date` are reported in `dropped` (#759).** `xsd:date` is outside the OWL 2
  datatype map; rustdl keeps it with an order among its own values but no disjointness from any
  other datatype, so `DataPropertyRange(p xsd:date)` + `DataPropertyRange(p xsd:integer)` +
  `C ⊑ ∃p.rdfs:Literal` left `C` satisfiable with `dropped` empty and `completeness_guaranteed`
  true. Every kept axiom that uses `xsd:date` (as a data range or a literal's datatype) is now
  counted as `<kind>: approximated (xsd:date: outside the OWL 2 datatype map, cross-datatype
  disjointness only within a single data range)`, so `dropped_axioms` / `DroppedAxiomsWarning` report it and the answer is no
  longer certified. Answers do not change. Every other datatype outside the map (`xsd:time`,
  the `g*` types, the durations, `xsd:anySimpleType`, `xsd:QName`, …) was already dropped and
  reported; the survey is in `docs/datatype-coverage.md`. A datatype defined through
  `xsd:date` (`DatatypeDefinition(:d xsd:date)`, transitively) counts as `xsd:date`.
- **A bare `rdf:langString` range is disjoint from non-text datatypes.** Found by the #759 survey:
  `DataPropertyRange(p rdf:langString)` + `DataPropertyRange(p xsd:integer)` + `C ⊑ ∃p.rdfs:Literal`
  left `C` satisfiable with `completeness_guaranteed` true (`HermiT`: unsat). The bare range is
  now disjoint, like `rdf:PlainLiteral`, from the numeric, temporal, boolean and `anyURI` keys.
  `rdf:langString` is reserved vocabulary outside the OWL 2 datatype map, so such an input is
  not OWL 2 DL. rustdl assumes the RDF 1.1 value space (Concepts §3.3, Semantics §7), on which
  `HermiT` diverges (it reads plain strings in), and every axiom using `rdf:langString` is now
  counted in `dropped` as `approximated (rdf:langString: …; RDF 1.1 value space assumed)`, so
  no answer resting on it is certified. Answers are unchanged.
- **`diagnose` and `report` say when their list of unsatisfiable classes is not guaranteed
  complete (#752).** They took `classify`'s unsatisfiable set, where the wedge's trusted `Sat`
  answers first (#661, #674), and dropped its completeness signals: on `par1t` (`HermiT`: `Q`
  unsat) `diagnose` printed `# coherent: no unsatisfiable classes` with an empty stderr and exit
  0, and `report` said "No problems found … Sound by construction". Now `Diagnosis` carries
  `completeness_guaranteed` (classify's, voided too by a consistency give-up or trust, an
  unverified complex disjointness or an unencoded-chain block `Sat`), `trusted_sat_refutations`
  and `unencoded_chain_block_sats`. When the ontology is consistent and the list is not
  guaranteed complete, `rustdl diagnose` prints a `⚠  NOT GUARANTEED COMPLETE` stderr warning and
  a `# completeness: NOT guaranteed …` line after its consistency line (and no longer claims
  `# coherent` on an empty list), each naming the known reasons (trusted-Sat refutations,
  unencoded-chain block `Sat`s, trusted consistency, give-ups, unverified complex
  disjointness); `report`'s HTML gets a banner with the same reasons, "No unsatisfiable class
  found" in place of "No problems found", and a footer caveat; Python `diagnose` and `debug` emit the new `CompletenessNotGuaranteedWarning`. That is every
  consistent ontology outside the fragment where `classify --json` reads
  `completeness_guaranteed: true` (pure EL, nothing cut, dropped or trusted). No answer changes.
- **`owl_dl_verify::verify` no longer says `Verified` where conversion dropped or weakened
  the input (#744).** It now returns `Unresolved` with the conversion-gap reasons, as the
  CLI's `verify-el` already did. Before, a library caller got `Verified` on
  `DataPropertyRange(p, integer[3,5])` with `A ⊑ ∃p.{4.5}`, where `A` is unsatisfiable and
  the classification misses it (`data_case_split_risk`). A `Violated` keeps its violations
  and carries the reasons as unresolved rows. `verify-el` output is unchanged: its folds no
  longer add a reason the verdict already carries.

### Performance
- **The wedge no longer walks every blocking candidate for a node whose parent is an
  individual (#680 N2′).** With the nominal-parent guard on (the default), such a node can
  never be pair-blocked, but the scan refused each candidate in turn, which is quadratic on a
  chain of individuals. It now returns at once, with the same answer. `consistent` on an
  8,000-individual prune chain: 5.4–7.6 → 0.32–0.40 CPU-s. New stat:
  `SearchStats::nominal_parent_scan_skips`.
- **`RUSTDL_WEDGE_REFIRE_ALL=1` re-fires only nodes that have unblocked (#754, default still
  off).** Each pass of the #376 re-fire loop re-pushed every event of every recorded node,
  and almost all were still blocked or pruned, so they only skipped their generation again
  (`ore_ont_15108`: 2,293,504 such re-pushes against 1,154 real re-fires). A still-blocked
  node now stays recorded and is checked again on the next pass. Flag-on cost against
  flag-off, median of 5 interleaved reps: `ore_ont_15108` +24% → +4%, `ore_ont_1734` +23% →
  +2%, `galen` +2% → +2%. Answers are unchanged (the `late1` fixtures still give `HermiT`'s
  `G2 P PM Q X`), and flag-off output is byte-identical to main. New stats:
  `SearchStats::refire_done`, `SearchStats::refire_skipped`.

## [0.7.0] — 2026-12-17

### Breaking
- **`owl_dl_datatypes::CardRange::Str` holds a `StrRange`, not a `FiniteSet<String>`**, and
  `CardRange::as_str` returns `Option<StrRange>` (#722 stage PR3b). `StrRange::Top` and
  `StrRange::Set` are the old `FiniteSet` arms.
- **`owl_dl_reasoner::ClassificationStats` gained the public field
  `string_check_incomplete`**; a struct literal without `..Default::default()` no longer
  compiles. `QueryStats` and `InstanceFlags` gained it too, but both were already
  `#[non_exhaustive]`, so that is not a break for them.
- **`owl_dl_core::data_axioms::StrSet` has a new variant, `Lang(Arc<LangKey>)`** (#728, #722 stage
  PR2a: spec-keyed string languages). An exhaustive `match` on `StrSet` no longer
  compiles; add an arm or a wildcard.
- **Python: the native tuples of `is_consistent`, `is_class_satisfiable`, `is_subclass_of`,
  `is_instance_of`, `instances_of` and `realize` end with `string_check_incomplete`.** The
  public wrappers are unchanged; they warn on it.
- **`classify_object_property_hierarchy` and `classify_data_property_hierarchy` decide the ontology's consistency, as `property-hierarchy` does (#736).** They took the light lazy route, which already errs on an `ABox` union, a `∀` or an object count, but misses what only #344's check or the main tableau finds, and dropped its give-up signal: on a data count (#344's case) or a TBox-only clash (#732's W8) they returned the hierarchy of an inconsistent ontology with no sign of it. They now run `classify_property_hierarchies`' checks: the cheap query guard, then one bounded decision (`RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY`, default ON; `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS`, default 2000 ms). An inconsistency is `Err(ReasonError::Inconsistent)`.
  - **Migration.** Calls compile unchanged, but they can now return `Err(Inconsistent)` on ontologies where they used to return a hierarchy, and each call can take up to the 2 s budget longer. For both hierarchies, call `classify_property_hierarchies` once instead of the two functions: it pays the decision once. Check the new `PropertyClassification` accessors before trusting a hierarchy: `consistency_undetermined()` (the decision gave up), `relies_on_trusted_consistency()` (consistent on an unproven model, as `consistent` reports it) and `unencoded_chain_block_sats()` (#712's count during the decision). `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY=0` restores 0.6's route for these two functions (the guard, then the light lazy check, with no per-query scope; its give-up now sets `consistency_undetermined()`), and the guard alone for `classify_property_hierarchies`.
  - **`PropertyHierarchies` is now `#[non_exhaustive]` and has a new public field, `unencoded_chain_block_sats`.** A struct literal or an exhaustive destructuring pattern no longer compiles; read the fields instead. Its `object` and `data` carry the same signals.
  - All three functions hold the per-query scope (`owl_dl_core::nonsimple::per_query_scope`, #674) themselves, so a library caller's decision matches `consistent`'s on a state-cap ontology: `lp3_tbox` (inconsistent per `HermiT` and Konclude) is now an error from each of them with no scope held by the caller.
- **The property disjointness and property materialization surfaces decide the ontology's consistency, as `property-hierarchy` does (#739).** `disjoint_{object,data}_properties_reporting`, `materialize_{object,data}_property_assertions_reporting` and `materialize_sub{object,data}property_axioms_reporting` (and so their non-reporting forms, the CLI's `disjoint` and `realize --properties`, and the Python `disjoint_*_properties` and `materialize_inferred_*` property functions) took the light lazy route: the cheap guard, then a wedge-only check on a non-empty answer only. On #732's wedge-only inconsistencies most of them answered, often with an empty answer, with no warning. They now run the same checks as `classify_property_hierarchies`: the guard, then one bounded decision under the per-query scope (#674), **on an empty answer too**. An inconsistency is `Err(ReasonError::Inconsistent)` (Python: `RustdlError`; CLI: exit 1).
  - **The flag is renamed `RUSTDL_PROPERTY_CONSISTENCY` (budget `RUSTDL_PROPERTY_CONSISTENCY_MS`, default 2000 ms).** The old names `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY[_MS]` still work as aliases; where both are set the new name wins. `=0` restores 0.6's light route exactly on these six functions (answers and CLI stderr), and the routes #736 documents on the hierarchy functions. `=report` now answers as `=0` and only traces the decision's verdict, labelled with the surface, so it never changes or weakens an answer. **`RUSTDL_QUERY_LAZY_CONSISTENCY=0` no longer reverts these six surfaces** (it governed their light check): use `RUSTDL_PROPERTY_CONSISTENCY=0`. New accessors `property_consistency_enabled`, `property_consistency_ms` and `property_consistency_report`; the old ones remain.
  - **The six `*_reporting` functions return `ConsistencySignals` in place of the `bool`.** It is a new `#[non_exhaustive]` struct with `consistency_undetermined` (the old `bool`, now set by the decision's give-up on any answer), `relies_on_trusted_consistency` (consistent on an unproven model, as `consistent` reports it), `unencoded_chain_block_sats` (#712's count) and `string_check_incomplete` (#722 stage 3b: string-language checks the decision's `RUSTDL_STRING_CHECK_WORK` budget cut; `disjoint --json` has the field too, and the CLI and Python warn on it). Migration: read `.consistency_undetermined` where you read the `bool`. `PropertyClassification::consistency()` returns the same struct.
  - New `disjoint_properties_reporting` and `materialize_property_assertions_reporting` return both kinds on one conversion and one decision; the CLI uses them, so `disjoint` and `realize --properties` pay the decision once. `disjoint --json` has a new `relies_on_trusted_consistency` field, and both commands print the trusted-consistency note.
  - Python: the six functions also emit `TrustedConsistencyWarning`. `data_property_values` / `inferred_data_property_values` keep the light route.
  - Cost: each call pays the decision, up to the 2 s budget (see the PR for measured figures). `justify … property` does not: its oracle reads the edge set behind the cheap guard only, since it decides consistency itself, so no decision runs per oracle call.

### Added

- **`docs/string-datatypes.md`**: what rustdl decides exactly for string datatypes, what it
  weakens or drops, and which signal reports each (#722 PR4). Known limitations for string
  unions outside `∃`, `rdf:PlainLiteral` facets, and three pairwise-meeting string ranges on
  the saturation fast path.
- **String facets in the generated-ontology net and the soundness net (#722 PR4).** Profile
  `data_string` (`scripts/gen`) draws patterns, length facets, string enumerations and their
  Booleans under ∃, ∀, Range, counts, Functional and the ABox. Its oracle is HermiT alone
  (Konclude has no `xsd:pattern` support), so the soundness net's new tier H records the
  single-oracle policy per row (`oracle_policy: hermit-only`), 101 fixtures. `check.py` never
  freezes a single-oracle fixture into `certified.txt` and refuses one listed there.
  `export.py --append` adds rows without the original sweeps' caches; `select_sources.py`
  gains `polarity_from_motif` and `include_shapes`.
- **`owl-dl-strings`: a property test of the regex front end on arbitrary text** (no panic,
  no stack overflow, deterministic), including deep nesting and wide counted repeats.
- **`owl-dl-strings`: XSD regular expressions and string-language automata (#722, stage
  PR1-lite).** A new internal crate, not yet used by the reasoner, so no answer changes.
  - An XSD 1.1 Appendix G regex parser with XSD semantics (implicit anchoring, `^`/`$`
    literal, `.` excluding CR/LF, `\s` as exactly four characters) and **strict
    escapes**. Constructs that need Unicode tables (`\p`, `\P`, `\i`, `\c`, `\w`, `\d`,
    their negations, class subtraction) were refused in this stage (the next entry adds
    them), as is a pattern whose unrolled size passes 20,000.
  - Complete, minimal, canonical DFAs over code-point intervals on the XML 1.0 `Char`
    alphabet: intersection, union, difference, complement, inclusion, emptiness, and
    counting (finite, past `u64`, or infinite). Length facets stay in closed form, so
    `maxLength 8000` costs no states. Every operation is bounded by a budget and returns
    an error instead of a guess.
  - Tested against checked-in answers of an independent XSD engine (JDK Xerces and the
    JDK W3C Schema validator, agreeing): 5,360 pattern rows and an 88,134-pair
    class-boundary differential. They agree everywhere except one adjudicated Xerces
    deviation: Xerces' `.` excludes U+2028/U+2029, which XSD 1.1 §G.4.2.6 includes.
    Property tests of the automata run against a reference matcher.
  - Subset construction and minimisation are metered and bounded in memory, and
    minimisation is Hopcroft's. A blow-up is refused within bounded work and memory
    (adversarial inputs can still take a few CPU-seconds before the refusal), and
    `maxLength 8000` intervals are answered exactly.
- **`owl-dl-strings`: Unicode categories and blocks, `\i \c \w \d`, and class subtraction
  (#722, stage PR-U).** Still not used by the reasoner, so no answer changes.
  - `\p{…}` / `\P{…}` with the 36 general categories XSD 1.1 names and every Unicode
    block, `\i \I \c \C`, `\w \W`, `\d \D`, and nested subtraction (`[a-z-[b-y-[c]]]`;
    a negated group is negated before the subtraction).
  - **One pinned Unicode version, 16.0.0**, from one checked-in snapshot of the UCD
    (`DerivedGeneralCategory.txt`, `Blocks.txt`; Unicode License v3, see NOTICE). The
    snapshot generates both the categories and the blocks through
    `scripts/gen-unicode-tables.py`; its output is checked in, and a test re-derives it from
    the snapshot. No other crate's tables are used, so a dependency update cannot change
    what a pattern means. XSD 1.1 allows any version from 3.1 on (§G.4.2.2, §G.4.2.3). The
    tables also agree, code point by code point, with CPython 3.14's `unicodedata`
    (16.0.0).
  - `\i` / `\c` are XML 1.1 `NameStartChar` / `NameChar` (the same as XML 1.0 Fifth
    Edition), including the supplementary planes.
  - Block names match exactly as XSD 1.1 normalizes them (`Latin-1Supplement`), with no
    case folding. Three Unicode 3.1 names that later versions replaced are accepted, as
    §G.4.2.3 encourages: `Greek`, `CombiningMarksforSymbols` and `PrivateUse`, each with
    the range that section lists. An unknown block name is refused: XSD 1.1 lets it mean
    every character, none, or an error, and refusing is sound under all three.
  - A second, independent XSD 1.1 oracle: elementpath 5.1.4 (Python), run offline from a
    pinned wheel at Unicode 16.0.0, beside the JDK's Xerces and W3C Schema validator.
    177,765 checked-in pattern/string rows (2,000 random patterns; every category, block and
    escape probed at each interval endpoint ±1 under Unicode 16.0.0 and the JDK's 13.0.0;
    and 398 patterns at the grammar's edges, most of them invalid). Every disagreement with
    an engine is excused only by one of 11 rules, each a documented departure of that engine
    from XSD 1.1, with the spec citation. The rule tags in the fixtures are recomputed on
    every run, so a stale or hand-added tag fails the test. The departures found:
    elementpath's bare `\w`/`\s` take Python's meaning, its `\i`/`\c` miss the
    supplementary planes, three of its class operations are inexact once a complemented
    escape is involved, it accepts some invalid patterns (`\p{Cs}`, `\p{Is}`, `[a--[b]]`),
    and it reads `[-\w]` as `[-]`. Xerces uses Unicode 13.0.0, gives supplementary
    characters no category, uses XML 1.0 Fourth Edition name characters, knows only
    Unicode 3.1 blocks, has an old `\d` table and accepts `\p{Cs}`.
  - A new budget field, `Budget::built_transitions` (default 4,000,000), bounds the
    automaton the subset construction builds before minimising, as a memory guard. A wide
    class under a long repeat (`\p{L}{0,8000}`) used to build about 11 million transitions
    (266 MB, 2 s) before the work bound stopped it; it is now refused earlier, in bounded
    memory. The guard sits far above the transition budget for the minimal automaton,
    because an intermediate automaton can be hundreds of times larger: `\w*\d\w{9}\w*`
    builds 3.5 million transitions and minimises to 12 states, and is decided. With the
    default budget, a Unicode class under a counted repeat of more than about 90 copies
    (`[\p{L}\p{N} ]{1,255}`) has no exact language (its minimal automaton is over the
    transition budget), and the caller keeps its approximation (lifted by the next entry).
- **`owl-dl-strings`: a single character class under a counted repeat is decided in closed
  form (#722).** `[\p{L}\p{N} ]{1,255}` (a `varchar(255)` column in a schema-derived
  ontology) and `\p{L}{1,8000}` were `Capped`: their minimal automata need 257 and 8,002
  states with ~1,500 transitions each. A pattern `P₁·C{m,n}·P₂`, where `C` is one class
  (or an alternation of classes) and every word of `P₁` and `P₂` has one length, is now
  the small automaton of `P₁·C*·P₂` plus the length interval `[ℓ₁+m+ℓ₂, ℓ₁+n+ℓ₂]`, which
  is the same language because a word's length fixes the repeat count. Both examples
  decide in a few milliseconds, with two states. The fold is used only where a proven lower
  bound on the explicit minimal automaton is over the budget, so every value the general
  construction decides is unchanged: a differential over random patterns and budgets
  checks equal values and `content_hash` wherever the general path decides, and language
  equality wherever it folds. A bare `C{m,n}` within the budget is built directly as its
  minimal automaton, structurally equal to the general path's. Intersection, `is_subset`
  and `difference` on folded languages are exact. A complement whose exact automaton is
  over the budget (that of `\p{L}{1,8000}`) is `Capped` in 0.3 s and 50 MB: the product
  construction now has the same pre-minimisation guard as the subset construction (it
  built ~11 million transitions, 217 MB, before the work bound stopped it). Not used by the
  reasoner yet: no answer changes.

### Fixed

- **A `DataIntersectionOf` is lowered exactly wherever a data range is (#722 PR4).** An empty
  intersection under `∀` or as a `DataPropertyRange` (`∀p.(a+ ∩ b+)`,
  `xsd:integer[≥5] ∩ xsd:integer[≤2]`, `xsd:integer ∩ xsd:string`) now means "no value"
  (`∀p.⊥`, range `⊥`) instead of dropping the axiom. A data cardinality, a complement or a
  union member over an intersection now uses the key the intersection folds to (an empty
  one folds the count: `≥n p.⊥` is `⊥` for n ≥ 1, `≤n p.⊥` is `⊤`) instead of dropping.
  Every former drop was signalled in `dropped`, so these were sound misses.
- **A data count over a decimal range counts integer values, and one over an integer range
  counts whole decimals (#742).** The integers are decimals (OWL 2 §4.1), but the tableau
  counted each value only in its own bucket: `i : ≤1 p.xsd:decimal[3,5]` with
  `p(i, "4"^^xsd:integer)` and `p(i, "4.5"^^xsd:decimal)` was **consistent, unsignalled**
  (`dropped {}`, not trusted). Now an integer demand is also a demand in the decimal bucket
  (over its decimal hull, which it implies), and a decimal demand that allows only whole
  numbers is also an integer demand; `4.5` is never counted in an integer range. The same
  holds for a `∀` filter of the other bucket (`∀p.decimal[0,1]` with the integer 5). The
  `DataIntersectionOf` spelling, which the lowering above newly sends down this path, is
  decided too. Kill switch `RUSTDL_DKEY_INT_DECIMAL_COPY=0` (default on) restores the
  per-bucket count, a miss again. Still not decided (on main too): a decimal that is not
  whole under an integer filter or range (`DataPropertyRange(p integer[3,5])` with
  `p(i, 4.5)` reads consistent, signalled by `relies_on_trusted_consistency` and the #589
  note).

- **`property-hierarchy` decides the ontology's consistency (#732).**
  - It checked consistency with the cheap query guard alone (`ABox` saturation, the EL
    closure, `abox_check`), which misses an inconsistency only the consistency wedge or the
    main tableau finds: a union, a `∀`, an object or data count, a TBox-only clash. The
    command then printed the hierarchy of an inconsistent ontology with exit 0 and no flag,
    as did Python's `object_property_hierarchy` and `data_property_hierarchy`.
    `ore_ont_4198`, `5014`, `7610`, `16321` and `16372` were among them (HermiT and
    Konclude: inconsistent).
  - One bounded consistency decision now runs after the guard, reusing its closure, the
    way `consistent` decides: the consistency wedge, #344's check of its `Sat`, then the
    main tableau. The CLI command and the Python functions hold the per-query scope
    `consistent` holds (#674). Its budget is `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY_MS` (default the
    lazy-query budget, 2000 ms; `0` is unbounded). An input with no individual that the
    saturator's fragment gate admits is decided by the guard's closure.
  - A clash is an error (`ontology is inconsistent`; Python raises `RustdlError`).
  - A give-up keeps the hierarchy and sets a new JSON field, `consistency_undetermined`,
    with a stderr warning (Python: `ConsistencyUndeterminedWarning`).
  - A consistency-wedge `Sat` that nothing verified, or a main-tableau model that rested on
    a pair block under unencoded role chains (#712), is taken as consistent and sets a new
    JSON field, `relies_on_trusted_consistency`, by the same rule as `consistent`, with
    `classify`'s note (Python: `TrustedConsistencyWarning`). The JSON also carries
    `unencoded_chain_block_sats`, as `consistent --json` does.
  - `RUSTDL_PROPERTY_HIERARCHY_CONSISTENCY`, default ON; `=0` reverts; `=report` runs the
    decision, prints its verdict on stderr and changes nothing.
  - The soundness net gains a `prophier` surface, scored on the `KB` item.
  - Measured in report mode on the 1,920-ontology pool, the 568 soundness-net fixtures and
    the curated set (60 s cap):
    - The 5 pool files it newly finds inconsistent are inconsistent per HermiT and Konclude.
    - All 76 such net fixtures are oracle-inconsistent.
    - It gives up on 11.7% of the pool files it decides. Those are files `consistent` cannot
      decide in 2 s either (on a 24-file sample: none under 6 s, median 21 CPU-s).
    - Its own time is a median of 22 ms, p90 2.0 s, max 5.1 s.
- **`classify` and `realize` find a data-value count clash in an EL ontology with an
  `ABox` (#730).**
  - `i : ≤1 p.{1, 2}`, `p(i, 1)`, `p(i, 2)` (#344's own case) was `consistent: true`
    from `classify` and listed types from `realize`, with `relies_on_trusted_consistency`
    set, while `consistent` said inconsistent. HermiT and Konclude agree: inconsistent.
  - Cause: an EL ontology goes down classify's saturation fast path, which returns before
    classify's consistency probe. Its pre-check took the consistency wedge's `Sat` as
    consistent, and the wedge does not count data values. Other ontologies already went
    through the probe, which runs #344's check.
  - The fast path now runs that check where the pre-check trusted the wedge and the
    ontology counts data values: one main-tableau run, bounded by
    `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS` (1000 ms), as `consistent` runs it. A clash
    makes the ontology inconsistent, so every class is unsatisfiable and `realize` returns
    `Inconsistent`. A model clears `relies_on_trusted_consistency`. A give-up keeps the
    wedge's answer and sets `consistency_undetermined`.
  - `RUSTDL_CLASSIFY_FAST_PATH_DATA_VERIFY`, default ON; `=0` reverts; `=report` prints
    the check's verdict on stderr and changes nothing.
  - Measured in report mode on every file that can count data values in an `ABox` (457
    of the 1,920-ontology pool, the soundness net and the curated set, by a prefilter that
    was checked on 586 files it rejects, with no file firing): the check runs on 2 net
    fixtures, both consistent per the oracle. It verifies them and changes no answer. No
    pool file reaches it. 10 pool files did not finish in 120 s and 9 don't parse.
- **A functional data property, or an unqualified `DataMaxCardinality`, now limits a
  qualified data count (found for #722; every datatype).**
  - `FunctionalDataProperty(:p)` with `:A ⊑ ∃q.(≥2 p.D)` left `:A` satisfiable, as did
    `∃q.(≤1 p ⊓ ≥2 p.D)`, for strings, integers, decimals, doubles, booleans and
    dateTimes alike. The unqualified `≤n p` names no data range, so the tableau's data
    count skipped it, and a qualified `≥2 p.D` builds no successors for the object `≤1`
    to merge. Only a told `C ⊑ ≥2 p` on a named class was caught (syntactically).
  - The count now takes `≤n p` as "at most `n` of `p`'s values in each datatype". A limit
    on a super-property also bounds its sub-properties' values; a limit on a
    sub-property never bounds the super-property.
  - Each limit is checked after the existing check it extends, so the search changes
    only where it finds a clash. `RUSTDL_DATA_UNQUALIFIED_LIMIT=0` reverts, and
    `=report` counts the clashes it would add (`cd_top_limit_unsat` under
    `--features counters`) without acting. Without that feature `=report` acts like `=0`,
    and says so once on stderr.
  - `classify` still took an EL ontology whose `ABox` counts data values as consistent on
    the consistency wedge's model, without the check `consistent` runs (#344); #730 above
    fixes that.
- **Facet-restricted `xsd:string` is reasoned with exactly (#722, stage PR2a).**
  - `DatatypeRestriction(xsd:string …)` with `pattern` / `length` / `minLength` /
    `maxLength` facets is now an exact string language (via `owl-dl-strings`), at every
    polarity, where #723 could only weaken it to `xsd:string` where positive. Two such
    ranges are related exactly: `[a-z]+` and `[0-9]+` are disjoint, `[a-z]+[0-9]` is
    inside `[a-z0-9]+`, `[a-z]{3}` with `maxLength 2` is empty. A literal is checked for
    membership (`"abc"` is outside `[0-9]+`), and values inside a limit are counted
    against it.
  - An empty language is lowered to `∃p.⊥`; a language of every string is
    `xsd:string`; a finite language of at most 64 strings is an enumeration, counted
    exactly like a `DataOneOf`.
  - A `DatatypeDefinition` (of any datatype) whose every use is substituted and kept
    exactly is no longer listed in `dropped`, so the issue's reproducer is now certified
    (`completeness_guaranteed: true`). A component that mentions a defined datatype is
    always converted through its substitution.
  - Unicode escapes (`\p{…}`, `\d`, `\w`, `\i`, `\c`) and class subtraction (#726) are
    keyed exactly too, and so are varchar-shaped patterns such as `[\p{L}\p{N} ]{1,255}`,
    which #727 decides in closed form. Not covered, and still weakened or dropped as in
    #723: a pattern whose automaton is over the compile budget, and pattern text over
    4 KB. The derived string types are keyed by the next entry (PR2b).
  - Relations between two languages are budgeted per conversion
    (`RUSTDL_STRING_LANG_WORK`, default 50,000,000 work units). A relation cut by the
    budget is answered as "not related" (sound) and counted in `dropped` as
    `"string language: relation over budget"`. Results do not depend on the
    process-wide cache of compiled languages.
  - Justifications and proofs show such a key as its restriction
    (`urn:rustdl-dkey:str:xsd:string[pattern "[0-9]+"]`), never its internal encoding.
  - `RUSTDL_STRING_LANG_KEYS=0` restores the #723 behaviour.

- **The derived string types are reasoned with exactly (#722, stage PR2b).**
  - `xsd:normalizedString`, `xsd:token`, `xsd:language`, `xsd:NMTOKEN`, `xsd:Name` and
    `xsd:NCName`, bare or restricted by `pattern` / length facets, are exact string
    languages (their XSD 1.1 patterns, with `\i` / `\c` the XML `NameStartChar` /
    `NameChar` productions), where #723 weakened them to `xsd:string` where positive.
    So `" a"` is no token, `"a:b"` is a Name and no NCName, a language tag has at most
    8 letters per subtag, and the hierarchy is derived (language ⊑ NCName ⊑ Name ⊑
    NMTOKEN ⊑ token ⊑ normalizedString ⊑ string).
  - A well-typed derived literal is its string: `"a"^^xsd:token` is `"a"`. OWL 2 has no
    whitespace normalisation, so `" a "^^xsd:token` is ill-typed; like a literal outside
    XML `Char`, it is never concluded from and is listed in `dropped`.
  - A string-set API with explicit budgets (`StrWork`, `subset_in`, `disjoint_in`,
    `intersect_in`, `is_empty_in`, `count_in`, `member`, `content_key`) for the coming
    per-node string reasoning; the conversion-time operations are wrappers over it and
    answer as before.
  - `RUSTDL_STRING_LANG_KEYS=0` restores the #723 behaviour for these types too.

- **String-language keys are counted by the tableau's datatype check (#722, stage PR3b).**
  A pattern, a length facet over more than 64 strings or a derived type is now a range
  of the string bucket (`owl_dl_datatypes::StrRange`), so `≥n`, `≤n`, `∀` and functional
  properties count values in it, and its key enters the range map behind #344's and
  #730's checks of a trusted consistency-wedge `Sat`.
  - Fixed: `x : ≤1 p.string[maxLength 1]` with `p(x, "a")`, `p(x, "b")` (Fable's #731
    review), and `⊤ ⊑ ≤1 p.xsd:token` or `x : ≤1 p.xsd:token` with two token values
    (#733 review), read consistent on every surface, trusting the wedge. They are
    inconsistent on `consistent`, both `classify` drivers, `realize`, `diagnose` and
    `disjoint`. The #733 sentinel `a_global_token_limit_counts_plain_values` passes.
  - A new per-node check: the string keys one value carries, positive and negated (`∀p.¬K`),
    must meet (`⋂ pos ∖ ⋃ neg ≠ ∅`), for finite sets too. Three keys that meet pairwise but
    not together (`Functional(p)`, `∃p.{a,b} ⊓ ∃p.{b,c} ⊓ ∃p.{a,c}`) are now unsat on the
    main tableau. Classes demanding values on a role whose values can carry such a
    conjunction are probed on the main tableau, since the wedge sees only pairwise
    disjointness. The EL saturator is unchanged: on its fast path these stay misses,
    signalled by #589's `data_case_split_risk`.
  - Relations between keys run on a fresh budget per product (`RUSTDL_STRING_CHECK_WORK`,
    default 2,000,000 work units). A cut product is unknown, never a clash (not empty, no
    capacity, a subset of nothing, never disjoint), and is counted in the new
    `string_check_incomplete`, which voids `completeness_guaranteed` but not `incomplete`.
    It is reported by `ClassificationStats`, `QueryStats`,
    `Realization::string_check_incomplete()`, `InstanceFlags`, `CeVerdict`, `CeInstances`,
    `PropertyClassification`, `PropertyHierarchies`, the `classify`, `consistent`, `realize`,
    `property-hierarchy` and `-expr` JSON, and Python `Classification.string_check_incomplete`.
    The CLI and the Python query wrappers warn on it.
  - `RUSTDL_STRING_LANG_COUNT=0` leaves language keys out of the range map and turns the
    per-node check off, as before this stage.

- **Axioms using a facet-restricted `xsd:string` are kept, weakened, instead of dropped
  (#722).**
  - `DatatypeRestriction(xsd:string …)` with `pattern` / `length` / `minLength` /
    `maxLength` facets used to drop every axiom that used it, directly or through a
    `DatatypeDefinition`. So `DataPropertyRange(:birthDate :date)` with `:date` a
    pattern-restricted string, plus `:Person ⊑ ∃birthDate.xsd:integer`, missed that
    `:Person` is unsatisfiable.
  - Conversion now rewrites such an axiom when it would otherwise drop it:
    - a datatype with a `DatatypeDefinition` is replaced by its definition at every use
      (exact);
    - a facet-restricted `xsd:string` is replaced by `xsd:string` only where that makes
      the axiom weaker (a positive occurrence: a property range, the superclass side,
      flipped by complements and max cardinalities);
    - an equivalence is split into its two directions, and each is weakened on its own.
  - A negative occurrence (the subclass side, inside a complement, a disjointness, an
    exact cardinality) still drops the axiom. Besides an exact `xsd:string` base, the
    six derived string types are weakened too (next entry); other bases are still
    dropped.
  - **`dropped` now also carries approximation keys.** An axiom kept only weakened is
    counted as `"<kind>: approximated (string facet → xsd:string)"`. Every
    `DatatypeDefinition` is still counted, under what became of it:
    `"DatatypeDefinition: approximated (…)"`, `"… substituted at use sites"`,
    `"… not substituted"` (a cycle, the size budget, or a use that still drops) or
    `"… not used"`. Callers that read `dropped` (such
    as the Python `Classification.dropped`) see those keys where they saw
    `"…: unsupported data range"` before. `completeness_guaranteed` stays `false`
    whenever `dropped` is non-empty, as before.
  - A split equivalence that loses a direction also keeps the #180 salvage of the
    original. A substitution larger than 10,000 data-range nodes (a definition chain
    that doubles at each level) is abandoned, and the axiom drops as before.
  - `RUSTDL_STRING_FACET_WEAKENING=0` turns the pass off.
  - Membership of literals in a pattern (the issue's option 2) is not implemented.
  - Evidence: 36 canaries adjudicated with HermiT (15 negatives, where a wrong polarity
    would report a false unsat or subsumption, and 2 substitution controls), a review's
    46 adversarial canaries (0 false positives), four sabotaged guards, and the two ORE
    pool files the pass touches. `ore_ont_9600` keeps 5 axioms
    weakened with no change in answers. On `ore_ont_15682` the substituted definitions
    add two equivalence groups, both confirmed by HermiT.

- **Axioms using a derived string datatype are kept, weakened, instead of dropped
  (#722).**
  - The six string types OWL 2 derives from `xsd:string` (`xsd:normalizedString`,
    `xsd:token`, `xsd:language`, `xsd:Name`, `xsd:NCName`, `xsd:NMTOKEN`) had no
    lowering, so an axiom using one dropped whole. `DataPropertyRange(:p xsd:language)`
    with `:A ⊑ ∃p.xsd:integer` missed that `:A` is unsatisfiable.
  - The same pass now replaces such a type, bare or with `pattern` / `length` /
    `minLength` / `maxLength` facets, by `xsd:string` at positive occurrences only, with
    the same polarity rules. Each value space is a subset of `xsd:string`'s, so the
    result is weaker. A negative or mixed occurrence still drops the axiom.
  - The `dropped` key names what was replaced: `"<kind>: approximated (xsd:language →
    xsd:string)"`, `"… (xsd:token facet → xsd:string)"`, several joined with `, `. The
    `string facet` key of the previous entry is unchanged.
  - Literals typed with these datatypes (`"a"^^xsd:token`) are handled as before.
  - In the ORE pool, 17 files use a derived type as a datatype. They keep 24 more
    axioms (15 `xsd:language` ranges, 8 `xsd:Name` ranges, 1 `xsd:NMTOKEN`), with the
    same answers. Conversion output is byte-identical on 40 other pool files.
  - Evidence: 30 canaries adjudicated with HermiT (16 negatives, including 5 typed-literal
    checks; 13 positives, 12 of them now found; 1 approximation-signal check). The 13th
    positive, a derived type in a complement under a data max, stays missed: its weakened
    form does not convert either. Four sabotaged guards.
  - `RUSTDL_STRING_FACET_WEAKENING=0` turns this off with the rest of the pass.

## [0.6.1] — 2026-12-14

### Fixed
- **The per-query commands answer the `late1` class right where the #671 encoding fell back on its state cap (#674).** Where main's analysis of the role hierarchy falls back on the state cap (on `ro`, and on `ore_ont_1066`, `11196`, `11553`, `15695`, `3794` and `7646` in the ORE pool), queries ran unencoded, and a `∀` over a role chain reached through a pair block could read `sat` where `HermiT` says unsat (`cap_lp3`; #712 counted it in `unencoded_chain_block_sats`). The CLI's `sat`, `subclass`, `explain`, `sat-expr`, `subclass-expr` and `consistent`, and Python's `is_consistent`, `is_class_satisfiable`, `is_subclass_of`, `class_expression_satisfiable` and `class_expression_entailed_subclass`, now retry such a fallback; the `RUSTDL_NONSIMPLE_REPORT=1` line then ends in ` retry=minimised` (printed by the query; `owl_dl_core::nonsimple::NonSimpleReport` keeps its 0.6.0 fields). Every role's automaton is minimised as it is built, before anything copies it (same language), and only the roles the encoding reads count toward the caps. On `ro`, the automata go from 107,607 states (13,817 in the largest role) to 1,076 (73), and the six ORE files encode too. `cap_lp3`, the new `cap_lp3_hier` (a 130-role transitive chain under `t`, which only minimising cures) and `cap_lp9_12` (#712's pinned guard hole) now read `Q` unsat, uncounted, on those commands. With `RUSTDL_NONSIMPLE_ENCODE=0` the counted `sat` is unchanged. `ro`'s `sat-expr RO_0002532` and `subclass-expr RO_0002534 BFO_0000004` give main's answers, now uncounted: 2.2 → 1.1 and 2.2 → 1.8 CPU-s. `ro`'s `consistent` decides as before, 0.2 → 0.8 CPU-s. The soundness net shows the gain: `consistent` on `c708-cap_inv1t` is no longer a miss, so its `known.tsv` row is gone (its `classify` and `realize` rows stay); `cap_lp9_12`'s query takes 15 CPU-s, against main's counted `sat` in 2. `classify`, `realize`, `instances`, `prove`, Python's other functions and library callers do not retry: their analysis is main's. Over the 1,130 pool files with non-simple roles (census time ≤ 20 s, plus every state-cap file), the plain and per-query encodings are byte-identical except on those six files, and an 87-file sample matches main's. They keep the fallback because encoded `classify` on `ro` loses its completeness signals (24 pairs past the per-pair budget, the consistency probe gives up; same content): the encoded regime's per-pair cost (residual B, `docs/known-limitations/tableau-blocking-outside-regime.md`). Tests: `minimised_automata_keep_the_language` (proptest), `the_per_query_scope_retries_a_state_cap_fallback_minimised`, `the_per_query_retry_counts_only_read_roles` and the ignored `ro_minimised_automata_keep_every_language` in `owl-dl-core`; `a_per_query_state_cap_retry_answers_the_late1_class` and the ignored `the_per_query_retry_answers_the_guard_miss` (`cap_lp9_12`, ~15 CPU-s release) in `crates/owl-dl-cli/tests/tableau_parent_eq_cli.rs`, where `a_guard_miss_in_the_rerun_is_counted` keeps the counted `sat` with the encoding off; `crates/owl-dl-py/tests/python/test_state_cap_retry.py`.
- **The wedge's seed saturation no longer explodes on an encoding with many universal states (#674).** The encoding puts a range or `∃R.⊤` domain that cannot go on letters on a universal state (`⊤ ⊑ X`). The EL saturator behind the wedge's seed (`RUSTDL_SAT_SEED`) then gave every class each `∀`-key reachable from `X`. On `ro`'s encoding (102 universal states) that is ~11M subsumer pairs over 6,790 classes, which did not finish in 150 s; unencoded it takes 16 ms. The seed now reads the encoding without those axioms. That is a subset of the wedge's input, so every seed is still entailed; the wedge keeps them. Encodings without universal states are unchanged (galen, wine). The 64 pool files that encode on main with universal states get a smaller seed input. On the 38 of them whose `classify` finishes on main within 60 s (one thread), main and this change give the same rows, unsat classes, equivalence groups and `consistent`, at 503 → 458 CPU-s in total. The other 26 time out on main and were not compared. Test: `the_seed_input_drops_the_encodings_universal_states` in `owl-dl-reasoner`.
- **A wedge fixpoint that builds nodes, merges them into a nominal and prunes them over and over no longer runs to the deadline (#680, residual S2 of the #675 guard).** With the #675 nominal-parent guard on, the cycle prunes the nodes the NN guard used to refuse, so the #564 merge-churn guard, which counted only refusals, never fired. On #680's S2 fixture (7 axioms), one fixpoint built 35,573 nodes, merged 35,573 and pruned 11,858 before the 10 s deadline. The #564 predicate now also counts the nodes pruned since the fixpoint began, but only once the fixpoint has built 16 times the nodes it started with (`RUSTDL_WEDGE_CHURN_COUNTS_PRUNES`, default on, `=0` reverts; pinned in `flag_defaults.rs`). The growth condition keeps a finite `ABox` from reading as churn: the consistency wedge makes every individual a nominal, and in Fable's review inputs (S2 without its cycle, plus 300 to 4,000 individuals; Konclude: consistent) each individual prunes a few nodes. Counting every prune turned those from `consistent` into `unknown`. S2 now stops with `Stalled` at once: `consistent` takes 0.01–0.03 CPU-s (was 10.0), and `classify` 0.13 (was 12.0) with `consistency_undetermined` false. The verdict is unchanged on S2, on the adversarial inputs (at main's cost or less) and on S1. The stop only ever returns `Stalled`, and with the guard off nothing is pruned. Measured frame: the soundness net's 153 nominal cases, a 90-file sample of the 448 ORE files with a nominal class, and Fable's census of the old rule over part of the 1,160 ORE files with an `ABox`. Tests: `s2_prune_regenerate_cycle_ends` (no longer ignored), `s2_cycle_runs_to_the_deadline_when_prunes_do_not_count` and `a_finite_abox_that_prunes_is_not_churn` (new fixture `S2_adv_300_finite_abox_prunes.ofn`) in `crates/owl-dl-reasoner/tests/wedge_nominal_parent_guard.rs`, and `merge_churn_counts_prunes_only_since_the_base_and_past_the_growth` in `owl-dl-tableau`. S1 (#680) is a different loop and is not changed.
- **`consistent` takes the same path on every run of the same input when it re-checks the `ABox` after a give-up.** The #182 component retry was skipped when the whole ontology's preparation time × the number of batches exceeded the retry's 60 s budget. That is a wall-clock product, so an input near the line ran the retry on some runs and not on others: `ore_ont_5548` (89 batches × 620–700 ms) took 21 CPU-s on 2 of 5 runs and 79–81 CPU-s on 3, where every batch gave up. The answer was the same either way. The retry is now skipped when there are more than `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES` batches (default 32, pinned in `flag_defaults.rs`). `ore_ont_5548` skips it on every run (5 of 5, 20.9–21.3 CPU-s). The #182 ECO+GENEPIO merge (6 batches, the one input the retry is known to decide) still answers `inconsistent`. Over a 150-file random sample of the ORE files with at least 65 assertions, no file with 32 or fewer batches was skipped by the old gate, and none of the 17 files above 32 that it would have run reaches the retry at the default budget, so no answer moves there. What the cap gives up: an input with more than 32 batches, cheap preparation and a batch that would decide quickly, which the old gate let run, now stays `unknown` (exit 3, `"incomplete": true`): the #182 reproducer plus 2,200 disconnected assertions (36 batches) at `RUSTDL_CONSISTENCY_FALLBACK_MS=0` was decided in its first batch and no longer is. At the defaults the wedge decides that file, and no default-path loss is known. Raising `RUSTDL_CONSISTENCY_COMPONENT_MAX_BATCHES` recovers it; see `docs/known-limitations/abox-component-retry-batch-cap.md`. Tests: `component_retry_runs_below_the_default_batch_cap` and `component_retry_over_the_batch_cap_keeps_the_give_up` in `crates/owl-dl-reasoner/tests/consistency_give_up.rs` (the #182 reproducer at 31 and 61 batches).

## [0.6.0] — 2026-12-13

### Breaking
- **`owl_dl_core::ConversionError` has a new variant, `TooDeep { depth, limit }` (#699, #707).** The enum is not `#[non_exhaustive]`, so a library caller's exhaustive `match` on it no longer compiles; add an arm (or a wildcard). The CLI and Python surfaces are unchanged in shape: a too-deep input is a clean error there.
- **Public structs that callers can build gained public fields.** Each has only public fields and is not `#[non_exhaustive]`, so a struct literal without `..Default::default()` no longer compiles:
  - `owl_dl_core::ontology::InternalOntology::nonsimple_out_of_profile`, `owl_dl_reasoner::ConversionFlags::nonsimple_out_of_profile` and `owl_dl_reasoner::ClassificationStats::nonsimple_out_of_profile` (#692, #705);
  - `owl_dl_reasoner::WitnessPruneReasons::wedge_model_non_equality_block` (#661, #708).
- Nothing else in the public Rust API was removed or changed; the other additions are new items. The Python API only gains names (`NonSimpleOutOfProfileWarning`, `consistency_wedge_blocks_reverified()`, `unencoded_chain_block_sats()`, `nonsimple_out_of_profile()` on classification results).

### Added
- **A CI soundness net (#713, part of #363).** A new CI job, `soundness net`, runs rustdl on 568 fixed ontologies (`tests/soundness-net/`, provenance and tiers in its `MANIFEST.md`) and compares every answer with an oracle stored when the fixtures were exported: Konclude ∩ HermiT where they agree, HermiT with a hand proof where they disagree, and for 8 out-of-profile inputs only "finishes and reports the input as out of profile". The surfaces are `classify` (unbounded), `classify` under `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` (false positives only), `consistent`, `realize`, `sat-expr` and `subclass-expr`, each with its own table of completeness signals; a second pass at default budgets fails on false positives only. It fails on a false positive, a miss with no signal, a signalled miss `known.tsv` does not list (the ratchet), a lost completeness certificate, a hang or crash, or a changed input. The real ontologies (pizza, ro, sio, family, wine) are fetched by `scripts/soundness-net/fetch_real.py` from pinned URLs and sha256s, which `scripts/fetch-real-ontologies.sh` now shares. Green means nothing in the fixture set got worse; it is not a proof of FP=0. Only rustdl runs in CI; Linux only.

### Changed
- **A parse error from horned-owl's nesting limit now says what to do (#698).** horned-owl 7's OFN and Manchester readers refuse expressions nested more than 128 levels deep (a constant rustdl cannot change). The CLI's error and Python's `ParseError` now add a hint: the OWL/XML and RDF/XML readers have no such limit; rustdl's own limit of 30,000 levels applies to them (#699). In the ORE pool and the curated set only `ore_ont_15687` (206 levels) is affected, and it never had an answer: it times out under horned-owl 4 as well. See `docs/known-limitations/ofn-manchester-nesting-limit.md`; test `crates/owl-dl-cli/tests/nesting_limit_cli.rs` (the hint removed fails it).

### Fixed
- **A per-query `sat` on an ontology with role chains the #671 encoding does not cover no longer runs to its deadline (#712).** Since #664 v5 the main tableau's pair-blocking requires the blocked node's and the blocker's parent edges to carry the same roles wherever inverses are read. Where chains are not encoded (a state-cap fallback, as on `ro`; a late unencoded reader; `RUSTDL_NONSIMPLE_ENCODE=0`), the chain rule puts the chains' `sup` roles on every expanded node's parent edge, so a fresh node never matched a blocker and the tree grew until the deadline: `rustdl sat-expr ro.owl RO_0002532` timed out. Such a query now runs main's rule first, under `RUSTDL_UNENCODED_CHAIN_STRICT_MS` (default 2,000 ms), and returns its answer when it decides; only when it gives up does it rerun with a relaxed comparison on the chains' `sup` roles (simple roles equal; the blocked edge's `sup` roles a subset of the blocker's; no `∃`/`≥` on the blocker that an extra `sup` role could serve). `ro`'s query now answers `satisfiable` in about 2.2 CPU-s. The answer is main's whenever the strict run decides within the budget, and otherwise a counted `Sat`. A new JSON field, `unencoded_chain_block_sats` (`classify`, `consistent`, `realize`, `sat-expr`, `subclass-expr`; Python: `rustdl.unencoded_chain_block_sats()`; a signal in the soundness net), counts every main-tableau `Sat` that rested on any pair block in such a context, including misses main already had there (`cap_lp3`); a stderr note says so, and `consistent` keeps `relies_on_trusted_consistency` on it. Input outside OWL 2 DL (#692's `nonsimple_out_of_profile` > 0) keeps main's rule only. A `classify` pair's budget (200 ms by default) is shorter than the strict run's, so `classify` pairs end with the strict run, as on main. One known miss is pinned: on `cap_lp9_12` (Fable's H1) the rerun reads `Q` `sat`, counted, where HermiT says unsat and main runs to its deadline; the rerun's guard does not see an `∃` on the blocker witnessed through a chain that starts on its extra `sup` edge. Tests: `uc1` (`ro`'s hang in six axioms), `uc1a`, `ml2t`, `ml2t_sup`, Fable's `lp1`/`lp2`/`lp4` with `cap_` and control variants, `cap_lp3` and `cap_lp9_12`, in `crates/owl-dl-cli/tests/tableau_parent_eq_cli.rs`. The soundness net's three #712 `HANG` rows on `ro` are removed.
- **`consistent` no longer trusts a wedge model that blocks a node by a strict subset (#661, the consistency half).** The hypertableau wedge blocks a node `n` by `m` when `L(n) ⊆ L(m)` and the parents' labels are a subset too. Unravelling the block gives the copy `m`'s surplus labels, and a clause that reads them across the edge (`∃R.B ⊑ X`, an inverse `∀`, a `≤` on the parent) can then fire at the parent with a head it lacks: the graph is not a model. The consistency wedge returned `Sat` on such graphs, and `consistent`, classify's `consistent`, realize and the single queries' consistency check answered `consistent` (trusted, `relies_on_trusted_consistency: true`) on inconsistent KBs: `nonsimple_regime_cli`'s `inv1t`, `ch2`, `ch3` and `ch2_trans` with `Q(abx)`, #686's `d28`, `pair2` with `Q(a)`, and the three #661 sentinels of `wedge_nominal_parent_guard.rs` (`HermiT`: all inconsistent). Now, after a `Sat`, the blocking scan is re-run on the final labels, and a block whose node labels, parent labels, parent-edge roles or parent `≤` list differ (a non-equality block) sends the question to the main tableau, within its own budget (`RUSTDL_WEDGE_BLOCK_VERIFY_MS`, default 2,000 ms) and with no `ABox`-components retry. The scan has a budget of the same length, and a scan that runs out counts as finding such a block (unbounded, it took 48 to 170+ s on graphs of ~250k blocked nodes), so the check adds at most about twice the budget to a run. A clash makes the KB inconsistent. A model makes `consistent` verified (`relies_on_trusted_consistency: false`), but only inside the #664 blocking regime (or where nothing reads a parent edge backwards): outside it the main tableau's own `Sat` can be wrong (`docs/known-limitations/tableau-blocking-outside-regime.md`), so it verifies nothing and the flag stays. A give-up keeps today's answer, `consistent` flagged `relies_on_trusted_consistency: true`, so no answer is lost and a wrong `consistent` is never unflagged (#686's `d28` is such a give-up; a give-up does not set `incomplete`, which reports only cuts). Realize keeps such a graph as its pseudo-model witness, as before, and reports it: `witness_prune_reasons` gains `wedge_model_non_equality_block` (so `witness_prune_may_drop` is set). `RUSTDL_WEDGE_CONSISTENCY_VERIFY_BLOCKS` (default on; `=0` reverts) and a new JSON count, `consistency_wedge_blocks_reverified`, on `classify`, `consistent` and `realize` (Python: `rustdl.consistency_wedge_blocks_reverified()`, cumulative over the process). Tests: `crates/owl-dl-cli/tests/wedge_consistency_blocks_cli.rs` (`pair2_abox`, its consistent control, `d28`, on every surface), the flipped ABox test in `nonsimple_regime_cli.rs`, the un-ignored sentinels; with the detector off, all seven fail. Also pinned: the scan's budget (`equality_blocks_only`: no count at the default, a count of 1 at `RUSTDL_WEDGE_BLOCK_VERIFY_MS=0`), realize's new reason on `pair2_abox_ctl`, and Fable's `cap_inv1t` canary (`inv1t` plus `Q(abx)` plus 2,100 unused transitive properties, past the encoding's state cap) and `inv1t` plus `Q(abx)` with `RUSTDL_NONSIMPLE_REGIME=0` or `RUSTDL_NONSIMPLE_ENCODE=0`, which must not read an unflagged `consistent`. Not changed: classify's subsumption and unsat answers from wedge models with such blocks (#661's classify half, still open), the query surfaces' light lazy check (#369), and the wedge's star-shaped and `≤` blocking limits.
- **A deeply nested class expression no longer aborts the process (#699).** Past a few hundred to a few thousand levels (about 500 on a 1 MiB stack, the Windows main thread; about 4,500 on 8 MiB), the OWL/XML and RDF/XML readers, conversion or a later pass overflowed the stack and the process died with `fatal runtime error: stack overflow` (exit 134), in the CLI, the library and Python alike. Now every depth up to a limit answers and every deeper input is a clean error, on any caller stack:
  - **A limit, 30,000 levels by default** (`RUSTDL_MAX_NESTING` changes it; the deepest expression in the ORE pool is 206). It is just below where the CLI overflowed after #706 (32,000 levels on a mixed chain, 34,000 on an `∃` chain, 8 MiB), so it refuses nothing the CLI answered. `owl_dl_core::nesting::nesting_depth` measures an ontology without recursing, and `convert_ontology` refuses one deeper than the limit with the new `ConversionError::TooDeep` (`a class expression is nested N levels deep, more than the limit of 30000`): CLI exit 1, Python `ParseError`, library `Err`. RDF/XML can hold a deep expression in flat XML (a chain of `rdf:nodeID` blank nodes), so the depth is measured on the parsed ontology, not the text.
  - **Stacks.** The CLI runs each command on a thread whose stack is sized from the input (`clamp(64 MiB, 64 × input bytes, 1 GiB)`, reserved, not committed; from #706). Python parses on a stack of the same size (`stacker::grow`, since a parsed ontology is not `Send`), and drops the ontology, and computes, renders and drops justifications and repairs, on one sized for its depth. `classify` under `RUSTDL_HARD_GLOBAL_DEADLINE=1` parses on a worker sized from the input (it had a fixed 64 MiB). The library entry points that copy or rebuild the input's axioms (justifications, repairs, laconic justifications, diagnosis, class-expression queries, `nonsimple_encode_ofn`) size their own stack, or refuse past the limit before copying. If a stack cannot be mapped, `with_stack` retries smaller, then runs on the current stack. Conversion runs on a stack sized for the measured depth, which covers horned-owl's recursive derived `Ord`/`Hash`/`Clone`/`Drop`. The 67 recursive passes over a concept (NNF, absorption, clausification, the fragment gates, the saturation, proof and verify helpers, the JSON renderer, …) move to a fresh heap segment when less than 512 KiB of stack is left (`owl_dl_core::nesting::deep`, `stacker::maybe_grow`), so the library answers at the limit on a 1 MiB caller thread.
  - **Tests.** `crates/owl-dl-cli/tests/deep_nesting_cli.rs`: OWL/XML, nested and flat RDF/XML, a mixed `¬∀¬`/`⊔`/`⊓` chain and a data-range chain, at 30,000 (answers: `sat`, `consistent`, `classify`, `explain`, and `subclass`, `justify`, `diagnose`, `realize`, `verify-el`, `disjoint` and hard-deadline `classify` on the chain), at 30,001 and at 50,000 (clean error), under a 1 MiB and an 8 MiB main stack, and `RUSTDL_MAX_NESTING` both ways; RDF/XML at 5,000 and, under a lowered limit, 5,001. `crates/owl-dl-reasoner/tests/deep_nesting.rs`: the library's `is_class_satisfiable`, `is_consistent`, `is_subclass_of`, `classify`, `nonsimple_encode_ofn`, justifications, repairs and diagnosis on a 1 MiB thread at 30,000, and every copying entry point past it. `crates/owl-dl-py/tests/python/test_deep_nesting.py`: Python on a 1 MiB thread, `justify`, `repair` and `PreparedOntology` included. The default is pinned in `flag_defaults.rs`.
  - **Not changed.** A library caller parses, builds and drops on its own stack: horned-owl's readers and its derived `Hash` and `Drop` recurse as deep as the input, and so do results that hold its axioms (`PreparedJustifier::nesting_depth` gives the depth to size a stack for). horned-owl's RDF/XML reader takes time quadratic in the nesting (about 4 CPU-s at 5,000 levels, 88 at 20,000), so a very deep RDF/XML file is slow to refuse. Nested data ranges were already dropped by conversion, and signalled (`dropped`), at any depth beyond the shallow forms; on a deep mixed chain the tableau's decision-depth cap can cut `classify` (`depth_capped_pairs`, flagged `incomplete`, as on main from about 2,000 levels).
- **A `DisjointUnion` member that is a union no longer loses its Horn half to the trigger-less fallback cap (#693, #711).** #600's fallback clausifies a `DisjointClasses` or `DisjointUnion` site whose member the body encoder rejects, and #613 caps the trigger-less ones at 2 per clausification. A member like `C2 ⊔ ∀s1.C2` counted as trigger-less as a whole, so past the cap the whole `(C2 ⊔ ∀s1.C2) ⊑ C4` was deferred, `C2 ⊑ C4` was lost with it, and the wedge returned a trusted `Sat`: `C2` unsatisfiable was missed. Such a site is now split into its top-level disjuncts: each disjunct with a soft trigger is its own GCI outside the cap, and the trigger-less rest goes through the cap as one. Each emitted GCI is entailed by the original axiom.
  - **Bounded.** A site is split only with at most 3 soft disjuncts (`SPLIT_SOFT_PER_SITE`) and while the clausification has emitted fewer than 64 soft GCIs (`SPLIT_SOFT_BUDGET`); otherwise, or past the DNF cap, it takes the old whole-axiom path. Unbounded, an `And` of k unions distributes into 2^k − 1 disjunctive clauses and cut the full tier on Fable's fixtures (20–29 s against 0.1–0.4 s).
  - **Cost.** On Fable's 32-site fixtures the bounded split costs what main does (0.11–0.44 CPU-s), except the target shape `n1` (0.09 → 1.20 s, with 32 more rows) and `n2`, an `And` of two unions (0.10 → 0.71 s, same rows, `complex_disjoint_unverified` 28 against 0): no answer is lost there.
  - **Evidence.** Against HermiT (`classify --json --pair-timeout-ms 0`): the issue's fixture and 10 more shapes that missed on main now match, with no false positive on either arm; shapes past the bounds miss as on main. Tests in `owl-dl-core/tests/complex_disjoint_flag.rs`.
- **Ontologies with large data-value disjointness families no longer run out of memory during conversion.** In a merge-aware role component (a functional data property, a `≤n`/`=n` data cardinality, or a functional super-property) every two distinct single values must be disjoint, and conversion seeded one `DisjointClasses` per pair: about 296M pairs on `ore_ont_4572` and 197M for one property of `ore_ont_8445`, which aborted on a 5 GiB allocation. A family of at least `RUSTDL_DKEY_DISJOINT_CODE_MIN` (default 64) single-value keys is now seeded through a binary code, ⌈log₂ n⌉ pairs of disjoint bit classes and one `key ⊑ bit` per key and bit, O(k log k) axioms; it entails exactly the pairwise disjointness over the original signature. The bit classes are hidden from every output like the other DKey classes, and families below the threshold convert byte-identically.
  - **Backstop.** `RUSTDL_DKEY_DISJOINT_PAIR_CAP` (default 16,000,000 candidate pairs per conversion) skips any component past it and records the skip in `dropped` (`DKey disjointness: component over pair cap`), so `completeness_guaranteed` goes false; it fires nowhere in the ORE pool. Both defaults are pinned in `flag_defaults.rs`.
  - **Answers.** 7 ORE files that aborted on main now answer: 4572, 2504, 5368, 1833 and 15655 consistent (Konclude and HermiT), 8445 and 4141 inconsistent (Konclude; HermiT cannot load them, but both reasoners find a 2-axiom subset of each inconsistent), plus `consistent` on 10425, 11126 and 16632, matching main's own `classify`. On the 49 data files whose conversion changes, every run that answers on both arms is identical, at 110 CPU-s against main's 375 and 0.5 GB peak memory against 5.7.
  - **Known cost.** `consistent` on `ore_ont_5548` is intermittently slower (about 70 s against 12–22 s on main, 2 runs in 5), same verdict. The cause is not the coding: the cheaper preparation sometimes falls under the `ABox` component retry's wall-clock feasibility gate, and the retry then spends about 60 s on batches that time out.
  - **Tests.** `crates/owl-dl-reasoner/tests/dkey_disjoint_coding.rs` (24 fixtures, Konclude and HermiT agreeing, each coded, pairwise and at the threshold), leak tests on the reasoner, 10 CLI surfaces and Python, and six sabotages each caught by a named test.
- **Restrictions on non-simple properties no longer stall the saturator, and are reported (#692).** OWL 2 DL forbids `Functional`, `InverseFunctional`, `Asymmetric`, `Irreflexive` or `DisjointObjectProperties` on a non-simple property (one that is transitive, the result of a property chain, or above one), and `≤n` with `n ≥ 1`, `≥n` with `n ≥ 2` or `Self` on one (`≤0`, which is `∀r.¬C`, is allowed); HermiT refuses such ontologies. rustdl reasoned with them, and the saturator's functional merge on a transitive property ran for minutes: 313 CPU-s on #692's 62-axiom file, 594 on a fuzz seed. The saturator now merges only on simple properties (`RUSTDL_SAT_FUNC_MERGE_SIMPLE_ONLY`, default on; `=0` reverts). The axioms stay, so the tableau and the wedge, which need simplicity only for termination and completeness, still reason with them: `Transitive(r)`, `Functional(r)`, `A ⊑ ∃r.B`, `A ⊑ ∃r.C`, `Disjoint(B, C)` still makes `A` unsatisfiable. Conversion counts such axioms: `nonsimple_out_of_profile` in `classify --json` and `consistent --json`, with a stderr note, and a non-zero count makes `completeness_guaranteed` false even when nothing is dropped. The fragment gates no longer hand such an ontology to the saturator alone (`classify`'s saturation route, the Horn short-circuit, `consistent`'s EL fast path, `realize`), since that run would lose what the skipped merge derives (#705 review: `Transitive(s)`, `Functional(s)`, `S ⊑ ∃s.A`, `S ⊑ ∃s.B`, `∃s.(A ⊓ B) ⊑ T` gives `S ⊑ T`, and with `⊤ ⊑ S`, `T ⊑ ⊥` an inconsistency). `explain`'s consistency branch, `prove` and `unlowered` report the count too, and Python has `Classification.nonsimple_out_of_profile` and `NonSimpleOutOfProfileWarning`, raised by every path-taking query. All 25 slow seeds of the fuzz profile that found it, and #692's file, now return in at most 1.3 CPU-s (`classify`) and 0.8 CPU-s (`consistent`). `RUSTDL_NONSIMPLE_DROP=1` (opt-in) drops the axioms instead, recorded in `dropped`, keeping their in-profile part (`RUSTDL_SALVAGE_DROPPED_CONJUNCTS`, as for #180).


## [0.5.0] — 2026-12-10

### Breaking
- **horned-owl 4.0 → 7.0 (#697).** horned-owl types are part of rustdl's public API: `owl-dl-reasoner`'s entry points take `horned_owl::ontology::set::SetOntology`, and the `rustdl` crate re-exports `horned_owl`. A library dependent must move to horned-owl 7.0 too. The CLI and the Python package are unaffected at the API level.
- **The OFN reader now rejects expressions nested more than 128 levels deep** (horned-owl 7's hard-coded `MAX_NESTING`, not configurable). One ORE ontology, `ore_ont_15687` (207 levels in one `SubClassOf`), parsed with 4.0 and is now a parse error; no other file in the 1,920-file ORE pool or the curated set hits the limit. Open as #698.

### Added
- **`RUSTDL_NONSIMPLE_ENCODE=1` splits an equivalence that would need a name read both ways (#671 PR 5; the encoding is now on by default, see Changed).** An `EquivalentClasses` or `DisjointUnion` member with a `∀` or `∃` over a non-simple role used to get an exact name `Z`, and each `Z` cost the wedge on every model: a `∀` one adds `⊤ ⊑ Z ⊔ ∃R.¬C`, a disjunction at every node; an `∃` one adds `Z ⊑ ∃R.C`, which builds a fresh witness at every node the back run reaches. Now such a member is split into its two `SubClassOf` halves, `A ⊑ M⁺` and `M⁻ ⊑ A`, as HermiT does with every equivalence (n-ary: each split member tied to a kept one; no kept member: a cycle; `DisjointUnion`: `A ⊑ ⊔Mᵢ⁺`, `Mᵢ⁻ ⊑ A`, `DisjointClasses(Mᵢ⁻)`). Members that need no name stay one equivalence, and `≤` qualifiers keep their `Z`. `EncodeStats::split_axioms` counts the splits.
  - **Why.** In the census of the encoding against the default (60 s cap), 8 ORE files timed out only with it (`12141`, `12433`, `16847`, `2901`, `9024`, `9890`, `14936`, `3262`), `9540` and `1478` lost their consistency answer, and `15993`'s realize took 114.6 CPU-s. `ore_ont_12433`: wedge branches per class 4 by default, 316 with a `∀` name. With the split (`ENCODE` against flags off, same binary, one run each) all 8 finish with the default's answers, in 0.6–1.2× its CPU but for `2901` (16.7 against 1.9 s: state classes in the wedge's pair-blocking labels, a separate fix), `9540` reads consistent in 0.8 s, `1478` and `1646` give the default's answers and consistency in 2.8 and 3.0 s, and `15993` realizes in 0.95 s, the same output as the default.
  - **Canaries** (`crates/owl-dl-reasoner/tests/nonsimple_split_canaries.rs`, the wedge engine on the input and on the encoding): a 32-step `∃t` chain with one `Aᵢ ≡ G ⊓ ∃t.Cᵢ` per step builds 33 nodes either way (529 encoded without the split); a 12-node spine under one `U ≡ G ⊓ ∀t.¬Cell` takes 0 branches either way (37 without the split). Hand fixtures from Fable's plan review (`crates/owl-dl-cli/tests/nonsimple_split_cli.rs`), each in six arms (flags off, `ENCODE`, `ENCODE`+`REGIME`, each with and without the wedge), all equal to HermiT: a reverse half reached through a stronger filler, a range and a `DisjointUnion` member, and two `≤` qualifier polarities.
  - **Sabotages**, each failing a named test: the reverse half built from the positive rewriting (`a_stronger_filler_reaches_the_reverse_half`, `a_range_reaches_the_reverse_half`, the property test), the forward half built from the negative one (the property test and the unit test), the `DisjointClasses` dropped from a split `DisjointUnion` (the property test), its reverse halves built positively (`a_disjoint_union_member_reaches_the_reverse_half`), and no split at all (both canaries).
  - **HermiT differential** (`classify --json --pair-timeout-ms 1000`; arms `ENCODE` and `ENCODE`+`REGIME`, each with and without the wedge): Fable's PR 5 populations (1,467 seeds, every one with a both-ways member; 1,462 adjudicable) and the 262 seeds of #682's and #684's populations whose encoding the split changes (260 adjudicable; the other 1,338 encode byte for byte as before). No false positive in any arm. Every miss is also one of the default's, but one: `a2/c192` with the wedge off, where the split loses an unsatisfiable class the old encoding found and the default misses too (wedge on, all arms right). The others: `a2/c18` (5 subsumptions, `incomplete: false`, the same in the default, the old encoding and with the split) and `a2/c202` (a missed inconsistency, also the default's); the rest are inside `incomplete: true`.
  - **Cost** (median CPU-s of 3 reps, arm order rotating, one core; flags off on main / `ENCODE` as shipped on main / `ENCODE` with the split): on the seven ORE files where the old encoding gained most, `14221` 15.60 / 6.21 / 7.29, `14601` 16.03 / 8.72 / 9.38, `15536` 14.29 / 4.54 / 4.99, `10127` 15.26 / 7.57 / 7.76, `15725` 16.75 / 7.88 / 9.98, `7203` 10.45 / 3.34 / 3.10, `15237` 9.54 / 3.45 / 4.31, the same answers in every arm. The split costs 0.93–1.27× the old encoding there and keeps 1.6–3.4× of its gain over the default. galen: main 10.82, the head with flags off 11.48, `ENCODE` 10.55 (5 interleaved reps of main against the head with flags off: 11.40 against 11.18); one `ENCODE` rep finds `Femur ⊑ BodySpace`, which the reference classification has and the 5 ms pair budget usually cuts. wine: 2.16 / 1.64 / 1.66, the same answers.
- **The tableau reads the automaton encoding too, and `RUSTDL_NONSIMPLE_REGIME=1` lets #664's blocking regime admit role chains (#671 PR 4; both on by default now, the encoding since #671 PR 5 and the regime lift since #674, see Changed).** With `RUSTDL_NONSIMPLE_ENCODE=1` and an encoding that applies, the main tableau prepares from the same encoded copy as the wedge, so every `∀` over a non-simple role is a run of state classes and no requirement travels along a chain edge. The chain and transitivity axioms stay, but a chain edge is only added between two nominal nodes (the `ABox` reads chains; a tree never needs one). With `RUSTDL_NONSIMPLE_REGIME=1` as well, the #664 regime's gate drops its "no role chain" clause for such a context, so the parent condition, indirect blocking and the safe-neighbour rule run on ontologies with chains or transitive roles. `RUSTDL_BLOCKING_REGIME_REPORT=1` adds `encoded=true lift=…`.
  - **Fallbacks.** No encoding (`encodable` other than `yes`, or no non-simple role) keeps the historical path. A query that interns a `∀` or `≤` over a non-simple role after preparation (a late unencoded reader) runs that query unencoded, with full chain edges and the historical gate (`RUSTDL_TRACE=1`: `tableau: late unencoded reader, this query runs unencoded (#671)`). `property_values` checks `¬R(a,b)` through PR 2's probe family (`X⁰` of `∀R.¬N_R` on `a`, `N_R` on `b`) when exactly one probe uses that role; a non-simple role with no family (a super-role of an asserted role, `pv671`) takes the late-reader fallback, which is sound. A `NegativeObjectPropertyAssertion` over a non-simple role is read through the encoding's `{a} ⊑ X⁰`, not lowered again. The encoding's fresh classes never reach an answer (`no_class_the_encoding_adds_reaches_the_output`).
  - **Answers** (`crates/owl-dl-cli/tests/nonsimple_tableau_cli.rs`, the wedge off so the tableau answers; unsat classes, flags off / ENCODE / ENCODE+REGIME, the last equal to HermiT): `ch2`, `ch3`, `ch2_trans` `[G2,X]` / `[G2,X]` / `[G2,P,Q,X]`; `late1` `[G2,P,Q,X]` / `[G2,P,PM,Q,X]` / `[G2,P,PM,Q,X]` (its `late1_ctl` stays satisfiable); `par1t` and `nc1t` `[]` / `[]` / `[Q]`; `inv1t` `[A,G,X]` / `[A,G,X]` / `[A,G,P,Q,X]`. Wedge-off `classify` with both flags equals HermiT on `ch2_trans`, `inv1t`, `late1` and `par1t`. Also pinned: reflexivity as `⊤ ⊑ ∃s.Self` and as `ReflexiveObjectProperty` (#679 review F3), an `ABox` chain through a middle individual, a negative assertion over a chain, and the probe path.
  - **Cost of the gate lift** (ENCODE vs ENCODE+REGIME on the 647 ORE files of #664's reach census with a role chain and an inverse reading; release, one thread, 10 s cap, arm order alternating): the lift applies on 531; 48 never build a tableau and 68 time out in both arms before reporting it. Of 510 files that finish in both arms, answers agree on 509. The other, `ore_ont_1707`, misses one subsumption with the lift at the default 5 ms pair budget, inside `incomplete: true`; at `--pair-timeout-ms 1000` both arms give the same answers and the lift's run is complete. Median CPU ratio 1.00 (0.57–1.50) over 476 files above 0.05 s, none beyond 1.25× and 0.5 s. Four files finish only without the lift at 10 s; rechecked at 120 s, three interleaved reps each, all four give the same answers: `14601` 9.1 → 9.7 s, `5359` 9.4 → 10.1 s, `2313` 7.4 → 16.4 s, `9540` 5.0 → 15.1 s. On the last two the time is the stalled-wedge consistency fallback: without the lift the main tableau gives up in 0.5 s without branching, with it the tableau searches until the wedge's deadline; both return no verdict.
  - **Against the default** (final head, 3 reps, arm order rotating, median CPU-s, main / flags off / `ENCODE` / both): galen 10.98 / 10.78 / 11.69 / 11.81; wine 1.66 / 2.09 / 1.95 / 2.05 (1.6–2.2 in every arm); `ore_ont_2313` 7.49 / 7.54 / 7.56 / 16.41; `ore_ont_9540` 0.94 / 0.96 / 4.99 / 15.33. Answers are identical, but on `9540` `ENCODE` turns `consistency_undetermined` from false to true: the consistency wedge stalls on the encoded clauses (from PR 3; `consistent` prints `unknown`), and the main tableau's fallback does not decide it either. Flags off, the final head costs the same as main: galen 10.89 against 10.89 and `ore_ont_15108` 14.30 against 14.25, 5 interleaved reps on one quiet core, the same output (the review's 4–6% did not reproduce, with its own pins either: 0.99).
  - The core, tableau, reasoner and CLI tests pass with the flags off (debug; `phase_attribution` needs 342 s). With both flags on, three tests that pin flag-off behaviour fail, each on the right answer: `sat_nominal_edges` finds two subsumptions its doc comments record as HermiT-entailed misses; `wedge_abox_coverage::flags_revert_each_fix` expects `N_TRANSITIVE` (transitive `r`, `r(a,b)`, `r(b,c)`, `¬r(a,c)`) to read `consistent` with its fix's flag off, and the encoding refutes it anyway; `per_query_fp_gate` refuses inherited flags by design (with `RUSTDL_PQ_GATE_ALLOW_ENV=1`: 23 calls, 0 false positives, 0 misses).
  - Fable's review of #684, folded in:
    - **F1, a false inconsistency with `ENCODE`.** The `ABox` comes from the encoded copy, so `ClassAssertion(∀R.C, a)` arrives as a state class, and `abox_check` asked the input's EL closure about that id, where it named an unrelated unsatisfiable class. `abox_check` now skips class ids past the input's. Canaries `fp62_min` and `fp242`, both consistent (HermiT), with the control `fp62_named`.
    - **F2, a missed entailment.** A query `∀R.¬{b}` the input had already interned was not seen as an unencoded reader, so `property-values` lost an entailed `t(a,c)` (`pvh_3hop_stale`). The reasoner now marks the context itself.
    - **F7.** The nominal-to-nominal chain edge is documented as a convenience that nothing sound depends on: it is incomplete beyond one anonymous middle.
    - Three sabotages (the guard removed in two places, the mark removed) each fail their canary.
  - Sabotages: 6 of 8 fail a named test. Building tree chain edges under the encoding fails only the unit test `encoded_chain_edges_join_nominal_nodes_only`, since it only adds `∃` witnesses (a wrong `Sat` through one would be a miss, and no answer-level canary is known). Two cannot fail one: lowering a negative assertion again besides the encoding's (redundant), and dropping the root-label filter (`report_pos` already drops unknown ids, so the filter is defence in depth).
- **`RUSTDL_NONSIMPLE_ENCODE=1`: the wedge reads the automaton encoding of `∀` over non-simple roles (#671 PR 3, default off).** Every wedge build (the classify wedge, the consistency wedge and its weaker tier, D′, the snapshot cache) clausifies one `Encoded` input. When the encoding applies it has no transitivity or chain clauses, as in HermiT: every `∀` over a non-simple role is a run of state classes, one edge at a time. Otherwise the input is borrowed unchanged, so the default path copies nothing. The tableau does not read the encoding yet (PR 4). Also:
  - a cap on the axioms the encoding adds (`RUSTDL_NONSIMPLE_MAX_AXIOMS`, default 250,000; fallback `output_cap`), since the state caps bound each automaton but not states × fillers (Fable's review of #679, F2);
  - a negative `∃R.⊤` (e.g. `SubClassOf(ObjectSomeValuesFrom(:t owl:Thing) :D)`) takes the first-letter rule rather than a universal state (F3);
  - the per-role state cap is 128 (was 64): on the 44 files 64 capped, 37 now encode (5 still hit a state cap, 2 the output cap). Answers are the same with the flag on and off, and classify CPU with the wedge reading the encoding is a median 1.33× (0.77–1.93×, three runs per arm) on the 17 of the 37 that finish within 300 s; the other 20 time out at 60 s in both arms.
  - Evidence: with the flag on and off, `classify` against HermiT on the original files (inverse right-side chains mirrored) has no false positive on 20 fixtures and the 30 smallest exposed ORE files. The `ch2` family keeps the wedge's own blocking gap (#661) in both arms.
- **`owl_dl_core::nonsimple::encode`: the automaton encoding of `∀` over non-simple roles (#671 PR 2, diagnostic only).** It rewrites a positive `∀R.C` over a non-simple role into state classes of `R`'s automaton (`X ⊑ ∀s.X'` per transition, `X ⊑ C` per final state; Horrocks, Kutz and Sattler 2006), a negative `∃R.C` into a name `Y` with `C ⊑ ∀R⁻.Y`, and a both-polarity position (an `EquivalentClasses` or `DisjointUnion` member, a `≤` qualifier) into an exact name. Domain and range axioms go on the first and last letters when each letter is itself a word of `R`, and to the general path otherwise. A non-simple role in an `ObjectPropertyAssertion` gets a probe family, and a `NegativeObjectPropertyAssertion(R a b)` over one adds `{a} ⊑ X⁰` for `∀R.¬{b}` and keeps the assertion. Fresh classes come after the input's (`urn:rustdl-nfa:`); nothing else moves. Nothing is encoded on a fallback or when no role is non-simple. A hidden `rustdl nonsimple-encode FILE --out OUT [--raw] [--drop-chains]` writes the result as OFN for another reasoner. No engine reads it yet (PR 3).
  - Tests: a finite-model property test (1,000 cases: an interpretation satisfies the input exactly when its extension by the fresh names' intended meanings satisfies the output), a structure check and a contract check (each fresh name has exactly its side axioms and the polarity its position needs), a reach test, and canaries per position. Each of 16 sabotages fails a named test.
  - HermiT conservative extension (the subsumption closure over the input's classes, unsat and consistency): with the chains kept or dropped, the encoding gives the same answers as the plain conversion on 18 fixtures and 30 ORE files; dropping the chains without the encoding changes 17 of the fixtures and 2 of the ORE files. HermiT cannot read `lrec3`'s plain conversion (its decomposed left-recursive chain is not regular in OWL 2's order).
  - The total state cap now counts both signs of an inverse pair, since the encoding uses `B_R` and `B_{R⁻}`; `Transitive(t)` reports `states=4`.
- **`rustdl nonsimple-report` and `RUSTDL_NONSIMPLE_REPORT=1`: the RBox analysis behind the automaton encoding of `∀` over non-simple roles (#671 PR 1, report only).** It collapses equivalent, inverse and symmetric roles into components, reads each chain as written (conversion splits a long chain into legs over auxiliary roles, which made a left-recursive chain look cyclic), finds the non-simple roles, checks regularity, and builds one automaton per non-simple role (Horrocks, Kutz and Sattler 2006), copying sub-automata rather than sharing them. It prints `nonsimple: components=… roles=… chains=… transitive=… aux_chain=… regular=… states=… max_role_states=… out_of_profile=… state_cap=… encodable=…`, where `encodable` is `not_needed`, `yes`, `aux_chain` (a decomposed chain it cannot read back), `non_regular`, `out_of_profile` or `state_cap` (`RUSTDL_NONSIMPLE_MAX_ROLE_STATES`, default 128 since PR 3, 64 before; `RUSTDL_NONSIMPLE_MAX_STATES`, default 4,096). No engine reads it yet, and with the flag on every other output is unchanged.
  - A property test checks that each automaton accepts exactly the words derivable from a random regular RBox (length ≤ 4, letters read through the role hierarchy); accepting more would be a false unsatisfiability once the encoding is wired.
- **Python: `rustdl.data_case_split_risk(path)` is public (#589).** It reports whether some data range may need reasoning by cases, the same flag every path-taking query warns on with `DataCaseSplitWarning`. It is exported like `universal_role_ordinary`; the private `rustdl._data_case_split_risk` it replaces is gone.
- **Every surface says when a data range may need reasoning by cases (#589):
  `data_case_split_risk`.** Data ranges lower to atomic keys and no engine splits a key
  into its values, so `C ⊑ ∃d.{1,2}`, `hasValue(d,1) ⊑ E`, `hasValue(d,2) ⊑ E` missed
  `C ⊑ E` (HermiT and Konclude derive it) with `completeness_guaranteed: true` and nothing
  dropped. The same held for a range covered by others (`int[1,10]` by `[1,5]` and
  `[6,10]`, integer by decimal ranges, `xsd:boolean` by its values, adjacent floats) and a
  range narrowing a filler (`Range(d, nonNegativeInteger)` with `∃d.(≤1)`).
  - The conversion now counts the data keys that may need a split: a key that is not a
    single value meets another key of its value space with no seeded `⊑` into it (integer
    with decimal and a range with its enumeration as one space; an IEEE zero point is two
    values), and every empty key (`int[5,1]`, `decimal(1.0, 1.0]`, float bounds with no
    `f32` between them), which the engines also treat as an atom, so `C ⊑ ∃d.int[5,1]`
    left `C` satisfiable, certified. A bare `rdf:langString` counts as meeting every string
    key, as HermiT and Konclude read it. The rule is coarse, role- and polarity-blind, so it can flag where nothing is
    missed.
  - The flag voids `completeness_guaranteed` (condition 12; a proved inconsistency masks
    it) on `classify`, the single queries (`QueryStats`), `sat-expr`, `subclass-expr` and
    `instances-expr`. It sits beside `universal_role_ordinary` in every JSON result and in
    `unlowered`, prints one stderr note beside every universal-role note, adds a banner to
    the `report` HTML, drops `explain`'s completeness claim and makes `verify-el`
    `Unresolved` (`DataKeyNeedsCaseSplit`, exit 3). Python reads it as
    `Classification.data_case_split_risk`, the expression results' field and
    `DataCaseSplitWarning`; the Protégé plugin warns on it.
  - Answers are unchanged: stating the split as a disjunction (Step 2 of the plan) is
    deferred. Measured through `unlowered` on the 1,920-file ORE pool (25 cut at 90 s, 8
    rejected): the detector flags 424 files, but of the 944 the classify fast-path gate admits
    only 2 lose the certificate (`ore_ont_11949`, `ore_ont_15635`), and 1 of the 911 realize
    admits.
- **Opt-in: the wedges can see complex `DisjointClasses` / `DisjointUnion` members (#600; `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT=1`, default OFF).** The wedge clausifier defers a member it cannot encode as a body (`∀`, `≤n`, `≥n`, …) and a `DisjointUnion` covering with any complex member, and skips (uncounted) the pairwise half for such a member. Both wedges trust their `Sat`, so `consistent` and `classify` miss what those axioms entail while `sat` / `subclass` (the main tableau) find it: `DisjointUnion(:C :A ∃r.B)` with `C(c)`, `¬A(c)`, `∀r.¬B(c)` reads consistent; `DisjointClasses(:A ∀r.B)` with `D ⊑ A, ∀r.B` leaves `D` satisfiable; `DisjointUnion(:C :A ∀r.B)` with `D ⊑ ∀r.B` misses `D ⊑ C` (HermiT and Konclude agree on all). **These misses remain at the default.** With the flag on they go through the GCI path (`a ⊓ b ⊑ ⊥`, `member ⊑ class`, `class ⊑ ⊔members`) where the body encoding fails, and at most 2 trigger-less fallbacks (`TRIGGERLESS_FALLBACK_CAP`) are emitted per clausification. It is opt-in because the fallback's `⊤`-bodied clauses have unbounded cost on growing ontologies: one trigger-less axiom beside a 200-class chain took 24.8 s and was cut (main 0.07 s, complete), and soft-trigger fallbacks with range axioms blow up too (64 axioms: 21.7 s, cut); a cut loses answers. A default flip waits for a cost guard (see the follow-up issue; the `#[ignore]`d sentinel `a_long_chain_with_one_trigger_less_axiom_stays_complete` gates it).
- **`classify --json` reports `wedge_clauses_deferred` (#600):** the classify wedge's own deferral events (complex disjointness members at the default, the antecedent DNF cap, the reflexive-derived cap), so the miss above is visible. A non-zero count prints a `NOT GUARANTEED COMPLETE` stderr warning and a `# wedge clauses deferred` line, as `wedge_clauses_refused` does, and Python's `Classification.wedge_clauses_deferred` carries it with an `IncompleteClassificationWarning`. The Protégé plugin does not read it yet.
- **`classify` can seed the individuals named in `TBox` nominals, and says when it did not
  (#608): `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS` (default OFF) and `tbox_individuals_unseeded`.**
  Every named individual exists in every model, so `{b} ⊑ ∃S.{a}` constrains every class whose
  model reaches `{a}` even with no `ABox`. Classify's per-pair probes never seeded `b` when it had
  no `ABox` axiom (the main tableau's seed carried only the `ABox`, the wedge only the probe
  root), nor, in the wedge, when the `ABox` named it only in `DifferentIndividuals`. On the
  issue's repro and seven more shapes, `subclass` derived a pair, or an unsatisfiable class,
  that classify missed with nothing reported. `HermiT` agrees on all eight and their controls;
  Konclude agrees on all but one, where it contradicts the semantics.
  - `RUSTDL_CLASSIFY_TBOX_INDIVIDUALS=1` seeds those individuals in both probes (in the wedge,
    one node per individual beside the root, when a clause head has a nominal), as #356 did
    for the per-query probes. Every one of these entailments is then found, through the
    default classifier and through the main tableau alone.
  - The signal is a separate field, not `incomplete`: `classify --json`
    `tbox_individuals_unseeded`, `ClassificationStats::tbox_individuals_unseeded` (with the
    count `tbox_individuals_unseeded_count`), the Python `Classification.tbox_individuals_unseeded`
    and its `IncompleteClassificationWarning`, and a stderr warning. `completeness_guaranteed()`
    requires it to be false (unreachable on PureEl, which admits no nominal; kept for the
    invariant). No answer changes at the default. Set on 56 of the 406 ORE ontologies with a
    nominal that classify finishes at 60 s.
  - Census of the flag over the 448 ORE ontologies with a nominal (60 s cap): outcomes
    identical on every file, and no ORE pair recovered. CPU +3.5% overall; on the 58 files where
    the flag seeds an individual and both arms finish, ×1.33 aggregate on the first 53 (median
    ×1.03, max ×2.05) and ×1.21 on the 5 the `DifferentIndividuals` case adds (max ×4.36, 6.0
    vs 1.4 s). On 3 files that the default 5 ms per-pair budget truncates on both arms, the
    seeded arm loses 1–4 rows; at `--pair-timeout-ms 1000` content is identical over 3 runs
    each. With the flag on, #533's `wedge_abox_blind` counts more models on input that also has
    `ABox` facts (a seeded node is a nominal every model touches). The default waits for a
    full sweep.
- **`classify` reports when its wedge trusted a model that was blind to `ABox` facts (#533):
  `wedge_abox_blind`.** Classify's wedge is given the facts of the individuals in the nominal
  reach only, and object-property assertions only under `RUSTDL_CLASSIFY_NOMINAL_OPA=1`. Its
  models are then models of a weaker KB, and classify trusted them (label prunes, candidate
  generation, the unsat probe, per-pair refutations). On the issue's three fixtures and five
  more probes (`X ⊑ ∃R.{a}` with unseen facts about `a`), `subclass` derived a pair, or an
  unsatisfiable class, that classify missed with `incomplete: false` and nothing else set. HermiT
  and Konclude agree on all eight and on their four controls. A ninth, from the PR review,
  has every fact given but the forcing individual absent from the model.
  - A completion with no nominal-labelled node can be united disjointly with any model of the
    full KB, so unseen facts cannot invalidate it. Only a trusted model that touches a nominal
    while some fact did not apply in it counts: a fact not given to the wedge, or one given
    for an individual the model does not instantiate (a pushed fact fires only on a node
    carrying that individual).
  - The signal is a separate field, not `incomplete`: `classify --json` `wedge_abox_blind`,
    `ClassificationStats::wedge_abox_blind` (with the count `wedge_abox_blind_models`), the
    Python `Classification.wedge_abox_blind` and its `IncompleteClassificationWarning`, and a
    stderr warning. `completeness_guaranteed()` requires it to be false (unreachable on PureEl,
    which admits no nominal; kept for the invariant). `RUSTDL_REPORT_WEDGE_ABOX_BLIND`, default
    ON. No answer changes.
  - `RUSTDL_CLASSIFY_WEDGE_ABOX_DEMOTE=1` (default OFF) demotes such a model instead: a class's
    label `Sat` becomes no verdict and a per-pair `NotSubsumed` goes to the `ABox`-seeded main
    tableau. All eight entailments are then found. Counted in `wedge_abox_demoted` (JSON and
    stats). Its default waits for a full sweep.
  - Census at the defaults over the 435 ORE ontologies with a nominal and an `ABox` assertion
    (60 s cap): 398 finish, of which 24 are inconsistent (never set) and 374 consistent. The
    signal is set on 353 of those 374, so expect it on almost any such input. All 398 already had
    `completeness_guaranteed: false`. The 29 that do not finish are cap-borderline or also time
    out on `main`. On the 3 that `main` finished, serial CPU is equal across 3 runs each.
- **How much weaker the trusted consistency wedge's KB is (#558).** The consistency wedge's `Sat` is trusted; a clause its matcher refuses never fires, and an encoding its clausifier defers it never sees, so that `Sat` can be a model of a weaker KB and hide an inconsistency. `consistent --json` gains `wedge_clauses_deferred` beside `wedge_clauses_refused` (and a stderr warning); `classify --json` gains `consistency_wedge_clauses_refused` / `consistency_wedge_clauses_deferred` (when classify relied on that `Sat`; a different wedge from its own `wedge_clauses_refused`); `QueryStats::wedge_clauses_deferred` and the matching `ClassificationStats` fields; Python's `is_consistent` names both counts in its `TrustedConsistencyWarning`. The deferred count is of deferral events, not axioms, and 0 does not prove the wedge saw the whole KB (some drops are uncounted). Other surfaces (`realize`, the expression queries, `justify`/`prove`, plain `classify`, Python `Classification`) do not carry the counts yet. No answer changes. Known miss this now signals: `DisjointUnion(:C :A ObjectSomeValuesFrom(:r :B))` with `C(c)`, `¬A(c)`, `∀r.¬B(c)` is inconsistent (HermiT, Konclude and the main tableau agree), but `consistent` reports it consistent, now with `wedge_clauses_deferred: 1`; #600 fixes the clausifier. Verifying such a `Sat` (#558's option 1) is not built: on the ORE pool it would reach one ontology (0 of 944 trusted `Sat`s have refused clauses, 1 has a deferral).
- **`prove --json --source-fallback` (#594).** A step proof that uses an axiom rustdl added during conversion (`builtin_axioms` / `derived_axioms`) now also carries a source-only justification (`justification_fallback`) when the flag is given, and a top-level `proof_uses_non_source_axioms` reports the first case. The Protégé plugin passes the flag and shows that justification instead of refusing the proof (#593), so its user gets an explanation. A failed or empty search leaves the proof as it is, with a note. The plugin retries without the flag if an older `rustdl` (a `rustdl.bin` override) rejects it.
- **Completeness signals for the class-expression queries in Python and Rust (#552).**
  - Python: `class_expression_satisfiable_result`, `class_expression_entailed_subclass_result` and `class_expression_instances_result` return `ClassExpressionVerdict` / `ClassExpressionInstances` (immutable, hashable mappings; fields named as the Rust accessors, `dropped` as sorted `(kind, count)` pairs) carrying the answer, `completeness_guaranteed`, `dropped` (the probed conversion's drops, the query expression's included) and the other signals. The bare functions keep their return types. All six emit the new `DroppedAxiomsWarning` when conversion dropped axioms; before, a Python caller could not tell a complete "no" from one over a lossy conversion.
  - Rust: `QueryStats::dropped_axioms` (the conversion's drop count, set on every single query, the `owl:Thing` / `owl:Nothing` shortcuts included) and `QueryStats::completeness_guaranteed()`, the one predicate `explain` and the expression queries now share. Before, a caller of `is_subclass_of_with_stats` had to call `dropped_axioms` separately to know whether `pure_el_mode` meant anything.
  - The expression queries' guarantee now also requires the KB's consistency to be neither undetermined nor resting on a trusted wedge `Sat` (`classify`'s conditions 6 and 8), and the instance query's requires the eager inconsistency check (`RUSTDL_QUERY_INCONSISTENCY_GUARD`, default on): with the guard off it answered an inconsistent KB with `completeness_guaranteed: true`. No CLI or Rust output changes at default flags (the Python warning is under Changed); the decision and its reasons are in `docs/assurance/completeness-guarantee-ledger.md`.
  - `explain owl:Thing owl:Nothing` (the consistency query) no longer says "input is pure EL; closure is complete" on input that is saturation-complete but not pure EL; it says the consistency was decided by saturation on a fragment where it is complete.
- **`--json` names a decision-depth cut (#574).** `instances-expr`, `realize` and `justify` carry `depth_capped`, and `classify` carries `depth_capped_pairs`. Each says that a cut hit the tableau's decision-depth limit, where a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` / `--pair-timeout-ms` or node cap does not help and the deadline-free probe (`=0`) may. Each implies `incomplete`. Additive in schema v1. `instances-expr --json` and `realize --json` now also print the cut warning on stderr, as `justify --json` already did; stdout is still one JSON object.

### Changed
- **The tableau's blocking regime admits role chains and transitive roles by default when the encoding applies (#674): `RUSTDL_NONSIMPLE_REGIME`, default ON, `=0` reverts.** #664's pair-blocking condition used to run only without a chain, so an unsat class read satisfiable on `sat`, `subclass` and `explain`, with no signal, as soon as the ontology also had an unrelated chain or transitive role. With the encoding (on since #671 PR 5) no requirement travels along a chain edge, so the regime's condition is enough there. New canaries at the defaults: `nonsimple_regime_cli.rs` (`par1t`, `inv1t`, `nc1t`, `ch2`, `ch3`, `ch2_trans`, against `HermiT`).
  - **Census** (the 531 ORE files where the lift applies, 60 s cap, against main 40250ef0): the 503 files the default finishes give identical answers, and CPU rises 965 → 982 s (+1.8%). Of the 28 the default does not finish, the regime finishes none that the default does not. The one real slowdown is `ore_ont_2313`, 6.3 → 15.6 s: the stalled-wedge consistency fallback used to stop at the node cap, and now searches until its 10 s budget (it gives up in both arms). On the per-pair path, residual B (state labels in blocking signatures) costs `slow55`'s `sat C3` 0.07 → 1.85 s.
  - **Still open (#674):** `classify` misses some of these unsat classes, because its unsat probe trusts the wedge's label model and the wedge's pair blocking has the same defect (#661). It withholds `completeness_guaranteed` there; the new test pins that and that no false unsat class appears. `consistent` has the same residual: with an individual typed with the unsat `Q`, `inv1t`, `ch2`, `ch3` and `ch2_trans` read `consistent` on the consistency wedge's model (`relies_on_trusted_consistency: true`, the same with the regime off), where `HermiT` says inconsistent; the main tableau (`RUSTDL_WEDGE_CONSISTENCY=0`) gives `HermiT`'s verdict on all six. `an_individual_in_an_unsat_class_makes_the_kb_inconsistent` pins both, and the default flipped back to off fails it on five fixtures.
  - The CLI suites `nonsimple_{wedge,tableau,split}_cli` set `RUSTDL_NONSIMPLE_REGIME=0` in their helper, as they do for the encoding, so their arms keep their meaning. The regime-gate report test pins all three lines (encoding off, regime off, defaults).
- **The EL saturator no longer blows up on deep or dense hierarchies (#688): four levers are now on by default.** A 1,600-class `SubClassOf` chain needed over 4 GB, and `A ≡ ∃p.B` chains of 300–400 classes 2.5 GB to over 4 GB, because the subsumer worklist re-pushed each pair once per intermediate class. The transitivity and existential-trigger rules were cubic or worse on these shapes, and so was the direct-super read-off. Each lever can be switched off with `=0`:
  - `RUSTDL_SAT_ENQUEUE_DEDUP`: a pair is queued at most once (an "ever queued" bit matrix and its transpose). Pairs are still recorded at pop, so the derivation order, the runtime synthetics, the closure and the `prove` output are those of the old engine. It costs two n×n bit matrices: peak RSS grows by 60–80% on 35k–45k-class inputs (`ore_ont_5612` 718 → 1,146 MB, `ore_ont_10175` 679 → 1,214 MB, `ore_ont_14934` 369 → 665 MB; output identical), 2% on go-basic.
  - `RUSTDL_SAT_TRANS_DIFF`: the transitivity candidates are a word-parallel row difference, minus pairs already queued. Same pairs, same order.
  - `RUSTDL_SAT_ET_LOCAL`: an existential trigger's head goes to the fact's own subject only; its subclasses get it by transitivity (the old rules stay while recording proofs).
  - `RUSTDL_FAST_DIRECT_SKIP`: on a transitive matrix, the direct-super pass skips supers another super covers.
  - On one core, `classify --json` on the issue's generators: chain 1600 goes from 32 s and 4.1 GB to 0.69 CPU-s and 20 MB; exists 400 from out of memory (over 4 GB) to 2.07 CPU-s and 14 MB; exists 300 from 18.2 CPU-s and 2.5 GB to 0.83 CPU-s and 11 MB, chain 800 from 4.6 CPU-s and 504 MB to 0.16 CPU-s and 13 MB. The output is unchanged on the curated corpus and the ORE samples measured; the full sweep and MISSED net are in the PR.
- **The automaton encoding of `∀` over non-simple roles is on by default (#671 PR 5): `RUSTDL_NONSIMPLE_ENCODE`, default ON, `=0` reverts.** When the encoding applies (`rustdl nonsimple-report` prints `encodable=yes`), the wedge and the tableau read it: every `∀` over a transitive or chain-implied role is a run of state classes, one edge at a time, as in HermiT. Before, both engines relied on materialised chain edges, and the tableau's pair-blocking could miss a requirement a chain carries to the grandparent (#671). `RUSTDL_NONSIMPLE_REGIME` (the #664 blocking regime admitting chains, #674) stayed off in this change; it is on by default since #674 (above).
  - **Sweep s689** (the 1,920 ORE files, main 8e0e9137 against the flip at f86aba74, 60 s cap, plus the MISSED net): no false positive. CPU −1.0% overall. 3 files finish only with the encoding (`2415`, `3562`, `4911`), and 14 now decide consistency (`10127`, `10425`, `10697`, `11207`, `12901`, `14154`, `14221`, `14601`, `15536`, `15621`, `15725`, `3164`, `5769`, `6272`). The one MISSED-net difference (`5707`, +1) is a truncation artefact: the answers are identical at `--pair-timeout-ms 1000`.
  - **Slower:** 6 files that main finishes in 32–55 s hit the 60 s cap. At 300 s all 6 finish with main's answers. Three are real slowdowns: `ore_ont_3282` 31 → 48 s, `5849` 27 → 53 s, `13928` 45 → 89 s. The other three (`6948`, `11395`, `13071`) were cap noise.
  - The CLI suites `nonsimple_{wedge,tableau,split}_cli` set `RUSTDL_NONSIMPLE_ENCODE=0` in their helper, so their "flags off" arms still mean the encoding off.
- **`horned-owl` 4.0 → 7.0 (parser + object model).** Source-compatible: no rustdl code change, only the workspace pin and `Cargo.lock`. The reader APIs rustdl uses (`io::{ofn,owx,omn,rdf}::reader::read`, `ParserConfiguration`, `ConcreteRcRDFOntology`, `model::RcStr`, `AsManchester`, `omn::parse_class_expression`) and the `Component` model surface `owl-dl-core::convert` matches are unchanged across the span. Resolver swaps the Manchester/OBO/OFN reader from `pest` to `nom` (6.0 rewrite) and bumps `quick-xml` 0.31 → 0.41. Full `cargo build --workspace --release`, `cargo test --workspace --exclude owl-dl-py` (419 suites, 0 failures), `cargo fmt --check` and `cargo clippy --workspace --all-targets --all-features -- -D warnings` all pass unchanged.
  - **Why: the 4.0 RDF reader silently dropped `owl:AllDisjointClasses` (and read fewer disjointness/property-kind facts), so DL ontologies under-classified.** horned-owl reads `owl:AllDisjointClasses` into the existing `DisjointClasses(Vec)` axiom (no new model variant), so the fix flows through the existing `convert.rs` `DisjointClasses` arm — no silent-drop of an unhandled variant. Also brings 5.0 `AllDisjointProperties` reading, 6.0/7.0 lax property-kind inference (from usage, then from the whole imports closure, [horned-owl #347](https://github.com/phillord/horned-owl/issues/347)), 7.0 strict leaving one-member n-ary axioms unparsed, and many RDF reader/writer robustness fixes (blank nodes, collections, SWRL, annotations).
  - **Canaries** (`crates/owl-dl-reasoner/tests/rdf_all_disjoint.rs`, from phillord's #687): an RDF/XML ontology with an individual in two members of an `owl:AllDisjointClasses`, and one with an edge in two members of an `owl:AllDisjointProperties`, are inconsistent. Both fail on horned-owl 4.0 (7b9f2ea5, where the axiom vanished and `is_consistent` said `true`) and pass on 7.0.
  - **Behavioural delta (sound direction, no new FP), two A/Bs against the 4.0 binary, `--pair-timeout-ms 0`:** (1) a minimal RDF/XML fixture asserting `owl:AllDisjointClasses(A,B,C)` with `D ⊑ A, D ⊑ B` — 4.0: `D` satisfiable, `dropped:{}` (the disjointness vanished inside the reader); 7.0: `D` unsatisfiable, correct. (2) pizza v2.0 (pinned commit) closure — 4.0: `consistent, unsat=0`; 7.0: `consistent, unsat={IceCream, CheeseyVegetableTopping}` (the canonical Konclude/HermiT result). Of the 5 direct-subsumption rows that differ, 3 are elided parents of the two now-unsatisfiable classes and 2 are direct-parent tightenings (`VegetarianPizzaEquivalent1/2 ⊑ Pizza` → `⊑ VegetarianPizza`, transitively preserved); consistency unchanged, nothing dropped, no row lost that is not re-entailed.
  - **Not run here (no provisioned oracle host):** the full FP=0 closure-diff net (`scripts/run-soundness-diff.sh`, needs the fetched corpus + Konclude/HermiT oracles). Run it before merging, since a reader change alters `convert` input corpus-wide even with no code change.
- **The wedge's blocking scan walks only the candidates that can block (#613 part B, B4; the same blocker).** `RUSTDL_WEDGE_BLOCK_LABEL_INDEX`, default ON, `=0` reverts.
  - A per-class index lists the nodes that carry each label. A scan over a parent-role bucket of 32 or more (or, under anywhere blocking, a graph of 32 or more nodes) walks only the nodes carrying the blocked node's rarest label. It applies the bucket scan's checks in the same ascending order, so it returns the same blocker.
  - The index is built at the first long scan, kept current by `add_label`, and undone on backtracking by a log.
  - Debug builds use it for every scan and assert that the full scan returns the same node.
  - On `ore_ont_15108`, blocking compares fall from 295.7M to 5.8M (−98%). Compares per call no longer grow with the graph: about 0.6 at any size, against 26 at 1,000+ nodes without the index.
  - CPU (one core, 3 interleaved reps, index on vs off): 15108 13.3–14.7 vs 14.7–15.7; `ore_ont_1734` 24.3–25.2 vs 27.5–28.9; `ore_ont_2232` 23.2–24.4 vs 27.7–29.5. Answers are identical.
  - `RUSTDL_TRACE_BLOCK_STATS=1` prints one line of blocking counters per wedge decide.
- **The wedge's blocking check is cached (#613 part B, stage 1; verdict-identical).** Three caches, each with its own kill switch (`=0` reverts):
  - `RUSTDL_WEDGE_LAZY_BLOCK_CHECK`: the open-disjunction scan asks whether a node is blocked only when the node has an open disjunction.
  - `RUSTDL_WEDGE_BLOCK_WITNESS`: the node that last blocked a node is re-checked with the scan's own predicate before a full scan.
  - `RUSTDL_WEDGE_BLOCK_MEMO`: one remembered "not blocked" answer, valid until a node ordered before it is written, a merge happens or the search backtracks.

  The witness and the memo answer only where the scan depends on the labels alone: no active nominal guard and no `≤` on a nominal, whose refusals feed the merge-churn guard. Debug builds re-run the scan for every cached answer and assert the two agree. Parity tests compare runs with the caches on and off: verdicts, node counts, branches and the churn counters.

  Classify CPU-s, one core, main 49f7a703 vs this branch, identical rows, unsat and equivalences:

  | Ontology | main | this branch | Change |
  |---|---|---|---|
  | `ore_ont_15108` | 61.4–62.1 | 14.2–15.3 | −76% |
  | `ore_ont_1734` | 48.8–49.1 | 26.8–27.1 | −45% |
  | `ore_ont_2232` | 48.9–49.5 | 26.9–27.1 | −45% |
  | wine | 1.22–1.58 | 1.01–1.07 | |

  #550 is not closed by this: a first query, or a "not blocked" answer outside the one memo slot, still scans the whole bucket.
- **`consistent`, `classify` and `realize` find what complex `DisjointClasses` / `DisjointUnion` members entail, by default (#613; `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT` now defaults ON, `=0` reverts).** #600's fix gives the wedges those members, but its `⊤`-bodied clauses can be costly (one trigger-less axiom beside a 200-class chain: 24.4 CPU-s and cut, against 0.06 s). So on an ontology with such a member (`owl_dl_core::clause::complex_disjoint_sites`; the classify-wedge census found such a deferral in one ORE file, `ore_ont_12698`) these surfaces now run in two tiers: the clause set without the fallback first, with the caller's budgets (main's answers at main's cost), then the full one under its own budget, `RUSTDL_COMPLEX_DISJOINT_VERIFY_MS` (default 30 000; `0` skips it). Positives from either tier stand; a negative is taken from the full tier, and where that tier was cut the weaker verdict stands and is counted in the new `complex_disjoint_unverified` (`classify --json`, `consistent --json`, `realize --json`, `ClassificationStats`, `QueryStats`, `Realization`, Python's `Classification` and the `is_consistent` / `realize` warnings, a stderr warning, and condition 13 of `completeness_guaranteed`). It is a miss signal, separate from `incomplete`. Other surfaces run every ontology in one tier; their cuts are ordinary give-ups. Ontologies with no such member run exactly as before. Justify's minimality no longer admits the `Horn` label on an ontology with such a member, since its oracle can be answered by the weaker tier. Costs on Fable's generators (single core): the 200-class chain stays complete with main's answers, at 24.9 CPU-s (the full tier is cut by its pair timeouts, `complex_disjoint_unverified: 73`); `softrange 64 64` at 28.9 CPU-s (the full tier hits its 30 s budget). That cost is the wedge's blocking scan, which #613's part B addresses.
- **`RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` verifies `Horn` too (#584 item 1).** The flag (default off) is meant to stop `classify` trusting the wedge's `Sat`. It exempted `Horn`, which #124 showed is not complete, from the label-prune verification. It never verified the unsat probe's label `Sat`, and the same-tier pass nominated supers from the unverified wedge label. Under the flag all three are now verified on every fragment but `PureEl`. Default answers do not change.
  - **It also fixes a silent node-cap miss for every unbudgeted caller (library `classify()`, `--pair-timeout-ms 0`), flag or not.** A tier-walk tableau probe with no per-pair budget that the node cap (`RUSTDL_MAX_NODES`, default 50,000) cut was folded into "satisfiable" with nothing counted, so the pair read "not subsumed" with `incomplete: false`. It is now recorded as undecided: same answer, but `incomplete: true`, as the budgeted path and the `incomplete` field's documentation (#574) already had it. Flag-off repro: Fable's `cap4` with `RUSTDL_HYPERTABLEAU_TRUST_SAT=0`, `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0`, `RUSTDL_CLASSIFY_SAME_TIER=0` and `RUSTDL_MAX_NODES=5` lost `X ⊑ Y` with `incomplete: false` on main. Cost: on 13 of 20 sampled `Horn` files the flag now gives no answer within 60 s, and with no budget at all a classify may not finish where the main tableau cannot decide what the wedge did (galen); any budget bounds it.
- **Python `justify*` and the HTML report claim minimality only when it is guaranteed (#625).**
  - **New result functions:** `justify_result` / `justify_all_result` and their `PreparedOntology` forms return a `Justifications` result: per-justification `minimal` (`minimal_guaranteed`), `enumeration_complete`, `saturation_oracle`, `in_fragment` and the existing flags.
  - **New warning:** `justify`, `justify_all`, the `PreparedOntology` forms and `debug` (once; `Root` / `Inconsistency` gain `minimal`) emit `MinimalityNotGuaranteedWarning` when a returned justification is not guaranteed minimal, because the ontology is outside EL/Horn or the saturation-only oracle ran (#584). For `justify_all`, a justification may also be missing. A give-up stays `IncompleteQueryWarning`'s.
  - **Behaviour change:** these functions now warn where they used to be silent, on most answers over an ontology outside EL/Horn, as the CLI's "minimality NOT guaranteed" note does. **Under `-W error` they raise**; `warnings.filterwarnings("ignore", category=rustdl.MinimalityNotGuaranteedWarning)` restores silence.
  - **Docstrings:** they no longer say "minimal" unconditionally.
  - **Report headings:** "(minimal justification)" only when guaranteed; else "(a justification; minimality not guaranteed)". #584's saturation-oracle inconsistency hit this case.
  - **`justify --all --json` `enumeration_complete`** is now also `false` when a returned justification is not guaranteed minimal: a search that is out of fragment or on the saturation-only oracle may have pruned a branch, as `repair`'s `complete` already reads it. Python's `justify_all_result` reads exactly `max` found as not known to be complete (it does not run the CLI's `max + 1` probe, whose extra search could set `incomplete` or the trust flag for a justification it then discards).
- **The Python class-expression queries now warn on dropped axioms (#552).** `class_expression_satisfiable`, `class_expression_entailed_subclass` and `class_expression_instances` emit `DroppedAxiomsWarning` when conversion dropped axioms from the ontology or the query expression, where they used to be silent. Under `-W error` (or `simplefilter("error")`) they now raise on such input. Since #597 the other Python queries warn too (next entry).
- **Every Python query now warns on dropped axioms (#597).** `classify` / `classify_bytes` (the kinds are in the new `Classification.dropped`), `PreparedOntology.justify` / `justify_all` (new `PreparedOntology.dropped`) and every other path-taking query (`is_consistent`, `is_subclass_of`, `realize`, `instances_of`, the `materialize_*`, hierarchy, disjointness, individual and property-value queries, `justify`, `justify_all`, `diagnose`, `repair` and `debug`, which warns once) emit `DroppedAxiomsWarning`, where they used to be silent. **Under `-W error` (or `simplefilter("error")`) they now raise on an ontology with dropped axioms**; `warnings.filterwarnings("ignore", category=rustdl.DroppedAxiomsWarning)` restores the old behaviour. As on the CLI, a proved inconsistency does not silence it. The path-taking queries take the drops from their own parse: the native converts the already-parsed ontology once more (`is_consistent`, `is_class_satisfiable` and `is_subclass_of` only when something was dropped) and never parses the file twice. This replaces #543's universal-role check, which parsed a file naming a top property a second time on every call. Cost, measured on go-basic (core-pinned, 3 interleaved reps, CPU-s): parsing is about 13.3 and conversion about 1.4, so the extra conversion adds nothing measurable to `is_subclass_of` (16.30 → 16.16) and +1.35 CPU-s (+8%) to `object_property_hierarchy` (17.23 → 18.58), the worst case: a query whose own reasoning is cheap. Peak memory is unchanged. The warning text no longer calls the answer a sound under-approximation, which an inconsistency verdict or a repair is not; it says an entailment may be missing.

### Fixed
- **classify no longer misses a subsumption through a functional super-role's merged successor (#691).** With two sub-roles of a functional role (`r1, r2 ⊑ rf`, `Functional(rf)`), `S ⊑ ∃r1.(X ⊓ Y)` and `S ⊑ ∃r2.X`, the two successors are one, so `∃r2.Y` holds. The saturator merged them, but passed the merged successor back to the sub-roles only when an arriving successor added something to it; here the r2 successor (`X`) adds nothing, so `∃r2.Y ⊑ H` never fired. When the consequence is `⊥` the miss is an unsatisfiable class reported satisfiable. The saturation fast path admits EL with functional roles, so classify reported the result as complete (`incomplete: false`; only `completeness_guaranteed: false`). An arriving successor that adds nothing now receives the merged one too.
- **An inconsistent `ABox` with a long chain into a nominal no longer reads `consistent` (#686).** The consistency wedge's nominal-witness guard (#376) refuses a blocker that stands for a nominal's `≤`-witness, following that through chains of such witnesses (the SHOIQ NN-rule cascade), but only 4 steps deep. With nominals and a `≤` on an inverse role (`InverseFunctionalObjectProperty`, `≤1 r⁻`), a node 5 or more generated steps up such a chain could block a copy of itself, and the merges the chain forces never reached it: `consistent` said consistent, with only `relies_on_trusted_consistency` as a signal. The guard now follows the chain to a fixpoint (each reachable node once). HermiT agrees with every fixed answer: all 22 such seeds of the fuzz's profile `g` (1,500 seeds) and a 10-axiom reproducer. Cost: none measurable (309 ORE nominal files: identical content, 749.2 against 751.2 CPU-s; wine unchanged; galen has no nominals, so the guard is off). Three of the 1,500 profile-`g` seeds that were answered now stall soundly, and 16 of 400 seeds of a fuzz profile aimed at regenerating chains: the guard's existing runaway (#680), now reached through longer chains and through witnesses the old walk missed (it shared one `visited` set across its whole search, so it could miss one even within 4 steps).
- **The wedge's prune no longer reads an inconsistent ABox consistent (#683).** Two routes, both from #676's merge-into-nominal prune, made `consistent` say consistent where HermiT says inconsistent (fuzz seeds g199, g1088, g1354; `classify` was already right on them):
  - **Orphans:** the prune followed raw parent indices, so the children of a node already merged into the pruned subtree stayed live. Their subtrees then blocked the regenerated nodes, and the clash never formed (g1088, g1354). The prune now follows representatives to a fixpoint through each node's list of generated children and of the nodes merged into it (kept as nodes are made and merged), and a merge also prunes the children of nodes already merged into the merged node.
  - **A lost witness:** a prune inside the #137 re-seed net's own pass took the only witness of an `∃` on the nominal survivor, whose label was already there, so nothing re-fired it, and the net ran once (g199). The net now repeats its pass while a pass pruned something, at most 8 more times, then `Stalled`.
  - **Backstops (detect only):** after a prune, an outermost `Sat` with an orphan or an `∃`/`≥` head without a witness is `Stalled`, never re-fired (a re-entry from the outermost frame gave a false inconsistency in review).
  - **Cost:** the prune and the link strip now visit only the pruned subtree and its neighbours, where #676's strip scanned every node per pruning merge (#680's N2′ chain). On that chain at 8,000 individuals, `consistent` takes 3.45 CPU-s against 5.60 on main (3 interleaved reps, medians, same answer); galen, wine and ore_ont_15108 are unchanged.
  - **Not covered:** profile `g` of the fuzz also has 22 seeds in 1,500 where every build, pre-#676 included, says `consistent` on an inconsistent ontology. That is #661's subset parent condition in a nominal pool, not this.
- **galen classify is back to its pre-#676 cost (#680).** #676 made the wedge refuse every merged-away node as a blocker. galen has no nominal but 369,000 such candidates, so blocks main took were refused, about 19% more nodes were built and the re-seed net reworked them: classify went from 11.3 to 27 CPU-s, with identical content. galen is not in the ORE pool, so the #676 sweep did not see it. A merged-away node is now refused only when the ontology has nominal classes, where its stale labels can hide an inconsistency (a narrower rule, refusing only under a nominal-carrying representative, reopened false `consistent` answers in review). In a nominal-free ontology it blocks as before #676: at worst a sound miss, as then. galen classify: 11.46 CPU-s against 11.20 on the pre-#676 build and 27.61 on the #676 build (3 interleaved reps, medians), identical content.
- **The wedge no longer blocks under a nominal parent (#675; the nominal instance of #661).** The consistency and classify wedges' pair blocking compares the two parents by subset, so a node whose parent was a nominal (`{i3}` plus everything `i3` holds) could block a copy whose own parent was not that individual. The copy never replayed what its subtree did to `i3`: in #675's file, `∃r2.{i3}` on a predecessor merged a functional successor into `i3`, and the blocked copy's did not. An inconsistent ABox read `consistent` (on the wedge's trusted `Sat`), and classify missed unsatisfiable classes with `incomplete: false` (the only signal was `trusted_sat_refutations`). HermiT agrees with every fixed answer.
  - **Fix**, under `RUSTDL_WEDGE_NOMINAL_PARENT_GUARD` (default ON, `=0` reverts):
    - A block whose pair has a nominal-carrying parent (resolved through merges) is refused, also in the witness cache's re-check. A pruned node never blocks, and neither does a merged-away node when the ontology has nominal classes (a nominal-free ontology blocks with them as before #676; see #680).
    - The guard alone did not terminate: a merge kept the younger node, so a nominal's representative moved down to every fresh `{a}` copy and nothing under it could block again. A merge now keeps the nominal (or the older of two nominal nodes), and never a pruned node.
    - A tree node merged into a nominal-carrying node (by a `≤` merge or the NN rule) has its subtree pruned and its `≥` witnesses regenerated (the hypertableau merge rule). The prune stops at nominal-carrying nodes.
    - When something was pruned, every live link into a pruned node is removed, and a node that loses a link loses its `≥`-done marks, so its `≥n` fires again. A `Sat` that still reaches a pruned node is reported `Stalled`, as a backstop.
    - D′'s base (#673) runs without the guard. Its `Sat` certifies nothing, and the merge rule would otherwise change which individual stays live, which D′'s open-disjunction gate reads.
  - **Reach.** Every individual the consistency wedge seeds carries a nominal, so the guard applies to any ABox with role assertions (683 ORE pool files), not only to ontologies with nominals in the TBox.
    - On the 349 pool files with a nominal, an at-most and an inverse (`consistent`, 60 s per file, measured before the review round), it fires on 181. No verdict or wedge outcome changes.
    - A differential fuzz against main (3,100 seeds over three generators, with HermiT on every difference) finds:
      - 0 false inconsistencies, 0 false positives, 0 lost answers and 0 new wedge stalls;
      - 4 inconsistencies and 5 classify answers gained, and 2 stalls cured.
    - Two structured profiles built around the stale-`≥n` shape (300 seeds each, from the review) give 0 false `consistent` and 0 lost answers (an earlier head had 45 and 45).
    - D′ keeps its base on every seed where main's is usable (800 seeds).
  - **Cost.** wine and family classify show no measurable change. On the fuzz, CPU matches main within noise. On an ABox chain whose `∃` witnesses merge into the next individual, `consistent` matches main at 8,000, 16,000 and 32,000 individuals (1.6 CPU-s at 32,000; an earlier head stalled there). A chain where every such merge also prunes a child still pays one full scan per merge (about 4× main at 8,000; `unknown` at 16,000): a known residual.
  - **Known residuals** (sound and signalled; `docs/known-limitations/wedge-nominal-parent-guard-residuals.md`): one fuzz TBox (k900183, 1 in 800 fresh seeds) where the wedge now stalls and `consistent` prints `unknown` (main: `consistent`); a prune-and-regenerate cycle that runs to the deadline, so classify sets `incomplete` and `consistency_undetermined`; and the full scan per pruning merge above.
  - **Still open (#661):** the same subset defect with a parent that carries no nominal (`nn_parent`, `subset_parent_anon`, `na2_abox`; `#[ignore]`d sentinels). The main tableau's half belongs to #672's parent condition.
- **The main tableau's pair-blocking reads the parent edge as the blocked node's copy would (#664).** It required only that the blocked node's parent carry a subset of the blocker's parent's labels. With inverse roles a blocker can lean on its richer parent: an `∃R⁻.K` met by a `K` parent under `InverseFunctional(R)`, a `∀R⁻` chain back to an ancestor, or a compound `≤1 R⁻.(∃W.B)` qualifier. The blocked node's unravelled copy has neither, so on the default path `sat`, `subclass` and `explain` read an unsatisfiable class satisfiable with no caveat, with the hypertableau wedge on or off (HermiT: unsat).
  - **The regime.** The new condition runs when the ontology has some inverse reading (decided through the role hierarchy, so `SubObjectPropertyOf(ObjectInverseOf(W) Wi)` with `∀Wi` counts) and no role chain (a `TransitiveObjectProperty` is lowered to one). `RUSTDL_BLOCKING_REGIME_REPORT=1` prints the verdict once per prepared ontology.
  - **In the regime:** the parents agree on `Rel(E)`, the concepts the restrictions and role rules reading the parent edge test (fillers and their complements, role-rule targets), on top of the subset; a node under a directly blocked ancestor is blocked too (indirect blocking, as in the SHIQ tableau); a suspended node is no blocker (its labels are stale); a nominal's `∃`/`≥` does not count a blocked neighbour (directly or indirectly) as its witness unless the nominal is that neighbour's tree parent, since the blocker's copy would drop that edge (the SHOIQ safe-neighbour condition; the nominal is revisited before a `Sat` leaf; `ne2`, `nc1`, `nkm3`, `na2`; `nc1` and `na2` read satisfiable on main's `sat` too); `∃`/`≥` wait while the node or its parent has an open disjunction (`RUSTDL_TABLEAU_GENERATE_LAST`, default on); and every query blocks anywhere, the deadline-bound ones included (`RUSTDL_REGIME_ANYWHERE_BLOCKING`, default on). Full parent equality (the first version) cost 100–360× on small inverse-heavy `TBox`es and lost `to_inf_18`'s definite "inconsistent".
  - **With inverses, in or out of the regime,** the parent edges must carry the same role sets: a merge can give one a second role (`ml1`, `ml2`).
  - **Outside the regime** the subset condition runs as before. With a role chain the parent condition is not enough (#671, `late1`), and the #664 shapes still read satisfiable there, with no signal (see the known limitation).
  - Blocking verdicts are memoised across trail generations below the smallest node index each one touched, so a satisfiable 2,000-deep chain costs 0.36 s against 0.34 s on main; with a nominal on the trail the kept verdicts are the "no"s no `≤` guard refused (a guard only refuses).
  - Measured against main, 3 interleaved reps, release, median CPU-s: answers identical except `late2` (main `sat`, HermiT and this `unsat`) and `inf12 sat`, now a definite "inconsistent" in 0.10 s (main `unsat` after 10.3 s). Small fuzz `TBox`es cost more: `to_inf_63` 0.08 → 3.24, `to_inf_17` 0.11 → 2.81, `to_shiq_115` 0.05 → 0.14; galen `sat StaphylococcusEpidermis` 2.04 → 2.31, wine `sat RoseWine` 19.5 → 19.9.
  - Forcing ancestor blocking in the regime (`RUSTDL_ANYWHERE_BLOCKING=0`) costs more: `inf12 sat` 12.4 → 28.3 CPU-s, the same answer. The regime blocks anywhere by default for that reason.
  - `classify` still trusts the wedge's `Sat` on these shapes (#661), so it withholds `completeness_guaranteed` there.
  - Kill switch: `RUSTDL_TABLEAU_PARENT_EQ_BLOCK=0` (default on) restores the subset condition.
- **Classify re-decides ABox-blind wedge models on the full ABox (#667).** Classify's wedge is given only the ABox facts in the nominal reach (#533), so a subsumption or an unsatisfiable class that follows from other facts was missed with `wedge_abox_blind` set. Now a blind model that touches an individual the full ABox constrains is re-decided on a shared base: the whole KB's ABox, saturated once per classify by Horn rules only (every fact entailed), with the class (and, per pair, `¬sup`) added as a fresh root. An `Unsat` there is certified and changes the answer; a `Sat` changes nothing and stays reported as blind. Both of #667's files are now answered by default (`E ⊑ D`; `C ⊑ A`, `C ⊑ D`, the latter also needing #669), as are Fable's `t4` and #604's `p6`.
  - **Cost:** measured on 3 interleaved reps, CPU-s. family (our worst case) goes from 13.41 to 14.57 (+8.6%, medians). A 43-file ORE census of ontologies with both nominals and an ABox goes from 161.7 to 162.7 (+0.6%), with identical content: the ORE corpus gains no answers, and one more file reports `incomplete`. Other ontologies pay nothing: the base is built only on the first relevant blind model. Once built, the second clausification is kept for the life of the classify, even when the base turns out unusable: peak RSS goes from 155 to 207 MB on `ore_ont_10391` and from 583 to 638 MB on `ore_ont_10006`.
  - **Small, deterministic budgets.** `RUSTDL_DPRIME_BASE_STEPS` (default 1000) bounds the base's saturation, and `RUSTDL_DPRIME_PROBE_STEPS` (default 2000) bounds each re-decision. Matcher work counts toward both. No clock is used, so answers do not depend on thread count or load. **Large instance data skips D′ and stays signalled:** when the base does not saturate within its budget (5 of the census's 38 bases fit), or a re-decision runs out (for example an individual with 2,000 asserted successors), the answer and `wedge_abox_blind` stay as before.
  - **A disjunctive ABox skips D′.** If the saturated base leaves an individual with an open disjunction, the base is not used, since a Horn-only saturation of it is not a model to decide against. The fuzz case `z182` is such a file: it stays a signalled miss (`wedge_abox_blind`).
  - `RUSTDL_CLASSIFY_DPRIME=0` turns it off. The per-pair queries (`subclass`, `is_subclass_of`) never build the base.
- **A data count the range cannot meet, or always meets, is folded to `⊥` / `⊤` at conversion (#645 residuals).** With `Range(d, xsd:boolean)`, `a : ≥3 d` read consistent under `classify` and `realize` (with `relies_on_trusted_consistency`), and `DisjointClasses(C, ≤2 d)`, `B ≡ ¬A` with `A ≡ ≤2 d`, a `DisjointUnion`, a domain, a chain or a range-borne qualified count left `C` satisfiable (a trusted wedge `Sat`). HermiT reads them inconsistent or unsat.
  - **Fix.** Conversion folds `≥n d.K` to `⊥` when `n` exceeds how many values of the range `K` admits, and `≤k d.K` to `⊤` when `k` reaches it, using every range on `d` and on its super-properties, and `K`'s own count. Only exact counts are used (booleans are two values; an IEEE zero counts two, the safe side); nothing is counted for string, language or plain `Top`, decimal or IEEE intervals, or keys over 64 values. A positive `≤k` is kept, since the tableau reads it. One that also occurs negatively (an equivalence, a `DisjointUnion`) folds only when its whole member becomes `⊤` or `⊥` (`A ≡ ≤2 d`), and the folded axiom is added beside the original; `A ≡ B ⊓ ≤2 d` keeps its count (a signalled miss, as before).
  - `prove` cites the original axiom with the range and property-inclusion axioms it relied on.
  - Kill switch: `RUSTDL_DKEY_CAPACITY_FOLD=0` (default on).
- **Two disjoint data properties sharing one value across buckets are refuted (#645 residuals).** `hasValue(d, 1) ⊓ hasValue(e, "1.0"^^xsd:decimal)` and `hasValue(d, 1.5f) ⊓ ∃e.{1.5f}` with `DisjointDataProperties(d, e)` read satisfiable. The shared-value check now compares integers and decimals as one exact decimal, IEEE values by bit identity within float or double (never a zero or NaN), and dates and dateTimes by key, across the point and enumeration buckets. Kill switch: `RUSTDL_DISJOINT_VALUE_CROSS_BUCKET=0` (default on). The pigeonholes, the IEEE zero, language-tagged values and `iset:` keys remain signalled misses (`docs/known-limitations/disjoint-data-values-and-unqualified-counts.md`).
- **A qualified data count outside the property's value space is refuted (#651).** `Range(d, xsd:boolean)` with `a : ≥2 d.{1, 2}` read consistent, and `C ⊑ ¬≤0 d.{1}` read satisfiable, as determined verdicts with no caveat. HermiT reads them inconsistent or unsat.
  - **Cause.** The tableau counts each datatype in its own bucket, so a boolean filter never met an integer demand. A qualified `≥n` over a data range creates no successor where the cross-datatype disjointness would clash.
  - **Fix, cross-family demands.** A data filter now confines every value to its value space, so a demand in another family clashes. The families are the integers with the decimals, float, double, string, boolean, anyURI and dateTime. `xsd:date` is left out, since no oracle adjudicates it.
  - **Fix, same family.** A set against an interval of one family is counted.
  - **Fix, classify.** Classify routes `C ⊓ ≤k d.K ⊑ ⊥` (from `C ⊑ ¬≤k d.K`) to the main tableau.
  - **Residuals.** Language-tagged, `plain:` and complement filters or counts set `data_case_split_risk`. A range-borne count is signalled through `trusted_sat_refutations`. See `docs/known-limitations/cross-family-data-counts.md`.
- **An unqualified `≥n` against a finite data range, and `DisjointDataProperties` sharing a value, are refuted (#645).** `Range(d, xsd:boolean)` with `C ⊑ ≥3 d` read `C` satisfiable. So did `Range(d, {1, 2})` with `≥3 d`, and `DisjointDataProperties(d e)` with `C ⊑ hasValue(d, 1) ⊓ hasValue(e, 1)`. The ABox form `a : ≥3 d` read consistent. HermiT reads them unsat or inconsistent.
  - **The worst case was a determined wrong answer.** The default consistency path read the ABox form consistent with `relies_on_trusted_consistency: false` whenever the pool held some other qualified data count. Its verification ran on a main tableau that was blind to the shape.
  - **Fix, unqualified counts.** The main tableau counts an unqualified `≥n d` (n ≥ 2, or `≥1` / `∃d.rdfs:Literal` on a disjoint data role) as `n` values of each bucket where `d`, or a super-property, has a data filter.
  - **Fix, disjoint data properties.** One single value demanded on both members of a disjoint pair, including through sub-properties, is a clash.
  - **Gates.** The consistency verification, the classify counting classes and the clash pre-filter all see both shapes when the class's own axioms carry them, including `C ⊑ ¬(≤k d)`. Where the count reaches the class indirectly (a definition two steps away, a `DisjointClasses` partner, a nested `∃`), classify still trusts the wedge, and `trusted_sat_refutations` signals it.
  - **Residuals.** Every disjoint data pair sets `data_case_split_risk`, so a negative answer about it carries the caveat. The cases the tableau does not decide are integer vs decimal, a point vs an enumeration of a non-integer type, pigeonhole, language tags, `+0` on both, and a filter through another super-property. `classify` and `realize` read the `ABox` count consistent, with the trust signalled. See `docs/known-limitations/disjoint-data-values-and-unqualified-counts.md`.
  - **ORE:** the new counting reaches 2 of the 584 data-bearing pool files. Both classify identically to main; on one, "consistent" is now verified on the main tableau rather than trusted from the wedge.
- **A numeric `DataOneOf` is disjoint from the other numeric datatypes (#650).** `DataPropertyRange(d, DataOneOf("1.0"^^xsd:float))` with `C ⊑ hasValue(d, "1.0"^^xsd:double)` read `C` satisfiable with `completeness_guaranteed: true`. HermiT reads it unsatisfiable: `xsd:float`, `xsd:double` and the `owl:real` family have disjoint value spaces. #86 seeded that disjointness for range keys only, so an enumeration key never clashed with a key of another numeric datatype.
  - Enumeration keys now join the #86 pairs (float and double against each other and against decimal and integer), both against range keys and against other enumerations. Integer against decimal stays per pair (#247), since every integer is a decimal.
  - With `RUSTDL_DKEY_ONEOF_SEED=0` the enumeration keys are still collected for the cross-datatype passes: the numeric pairs, the datatype families and `rdf:PlainLiteral`. Before, that flag also left a string, boolean or dateTime enumeration against a float one satisfiable and certified. The within-space passes still get nothing under that flag, which is a known limitation (`docs/known-limitations/dkey-numeric-buckets-are-not-disjoint.md`).
  - **ORE:** 62 of the 1,920 pool files have a `DataOneOf`, 7 a numeric one. One file gains new pairs (`ore_ont_10109`, 6), and its classify is unchanged (consistent, no unsat class, 481 closure rows; HermiT agrees). Conversion is byte-identical on 182 of 186 files dumped, and the one difference is that file.
- **A whole decimal beyond `i64` no longer reads as disjoint from the integers (#641).** `DataPropertyRange(d, xsd:integer)` with `C ⊑ ∃d.{1E20, 2E20}` (written as `xsd:decimal`) made `C` unsat, with `completeness_guaranteed: true`. The integer–decimal disjointness seeding read "not an `i64`" as "not a member". HermiT reads `C` satisfiable: `1E20` is an integer.
  - Membership of a decimal in an integer key is now exact. A whole value is compared as an `i128`. A value beyond `i128` lies past every `i64` bound, so it is in a range exactly when that range is unbounded on its side. Fractional values stay outside.
  - The matching subsumption edge (`{1E20} ⊑ xsd:integer`) is now derived too.
  - **Audit:** no other `i64` conversion on the `DKey` paths reads `None` as disjoint. The other callers either never return `None` or treat it as "may meet", drop the range, or under-count a clash.
  - **ORE:** none. 29 pool files mention `xsd:decimal`; the converted axioms are unchanged on the 27 that parse. On the issue's repro, `tbox-stats` differs and main says unsat where the fix says satisfiable.
- **Signed zero follows OWL 2: values by identity, facets by equality (#590).** `xsd:float` and `xsd:double` have two zeros. A literal value is read by identity, so `-0` and `+0` are distinct, while a facet is read by equality, so the range `[0, 0]` holds both (OWL 2 Structural Specification §4.2). rustdl merged the zeros everywhere, which gave five wrong answers. HermiT and the specification reject each of them, and all reported `completeness_guaranteed: true` where they were subsumptions:
  - `hasValue(d, -0.0) ⊑ hasValue(d, 0.0)`, in both directions and in the enumeration form `{-0} ⊑ {+0}`;
  - `∃d.double[0, 0] ⊑ hasValue(d, 0.0)`, since the facet range shared the `+0` point's key;
  - `≥2 d.double[0, 0]` read unsat, and so did the same set reached by intersection (`≥2 d.[-1, 0] ⊓ ∀d.[0, 1]`, or `Range(d, [-1, 0])` with `a : ≥2 d.[0, 1]`, read inconsistent);
  - `≥2 d.{+0, -0}`, `≥3 d.{+0, -0, 1}` and `≥2 d.({+0} ⊔ {-0})` read unsat;
  - `hasValue(d, -0.0) ⊓ ¬hasValue(d, 0.0)` read unsat, and `d(a, -0.0)` with `¬d(a, 0.0)` read inconsistent;
  - `DisjointDataProperties(d e)` with `d(a, 0.0)` and `e(a, -0.0)` read inconsistent.

  The fix:
  - A literal zero point keeps its own key, and the two zero points are disjoint. `DataOneOf` members keep their sign, as does the `DisjointDataProperties` value check.
  - The facet range `[0, 0]` gets its own key, written `[-0, +0]`, and facet bounds are written with `+0`. A facet range containing 0 sits above both zero points.
  - **Counting.** The concrete-domain bridge counts the IEEE zero point as two values, however the range is reached, and counts enumeration members by identity. HermiT agrees except on the `xsd:double` enumeration forms; the specification decides.
  - Newly derived: `{+0} ⊑ hasValue(+0)` (the #556 residual, now un-ignored), `hasValue(-0) ⊓ ∀d.{+0, 1}` unsat, and `Functional(d)` with `d(a, 0.0)`, `d(a, -0.0)` inconsistent (the specification's own example).
  - One residual stays, recorded in `docs/known-limitations/dkey-enumeration-case-split-and-signed-zero.md`: the case split over `[0, 0]` is missed. Whenever a `-0` value or the `[0, 0]` range occurs, every surface that trusts the saturator (classify, subclass, instance queries, realize) withholds its completeness guarantee.
  - **ORE:** no pool file has a `-0` value or a `[0, 0]` range (checked with a conversion counter). Of the 156 pool files with a `+0` value or a zero facet bound, 151 classify identically to main (rows, unsat, equivalence groups, `consistent`), and 5 time out in both builds.
- **An integer facet with an `xsd:decimal` literal is no longer dropped (#591).** `xsd:integer[minInclusive "2.0"^^xsd:decimal]` did not parse, so the whole range was dropped and `{2} ⊑ xsd:integer[≥ 2.0]` was missed. The integer value space is part of the decimal one, so the literal is now read as the decimal it denotes. A whole value bounds the integers at that value, with the usual ±1 for an exclusive facet. A fractional value bounds them at its ceiling (min) or floor (max), so `[≥ 2.5]` is `[≥ 3]`. HermiT and Konclude agree on all 14 canaries, including the fractional and negative ones.
  - **Crossing facets are empty.** `[≥ 2.5, ≤ 2.7]` is `[3, 2]` after rounding, and `[≥ 3, ≤ 2]` is empty as written. Either now lowers to `∃d.⊥`, so a class demanding such a value is unsat (HermiT agrees). Before, an empty range read satisfiable with the guarantee set.
  - **A facet literal must be an integer or a decimal.** `xsd:integer[minInclusive "2"^^xsd:string]` (or `"2.0"^^xsd:double`) had its lexical form read as the integer 2 and gave a false subsumption. Such a restriction is outside OWL 2 DL, and HermiT rejects it. The range is now dropped and counted in `dropped`, as #588 did for the other numeric types.
  - **ORE:** none. 27 pool files carry a numeric facet, and the converted axioms are unchanged on all of them. The instrument does detect the change: on the issue probe, `tbox-stats` differs and main says no where the fix says yes.
- **`SubDataPropertyOf` no longer gives a false subsumption by ignoring data ranges (#626).** With `SubDataPropertyOf(:d :e)`, `C ⊑ hasValue(d, 7)` and `hasValue(e, 1) ⊑ E`, the data-axiom preprocessing derived `C ⊑ E` (with `completeness_guaranteed: true`). It read `∃e.Y ⊑ E` regardless of Y. HermiT and Konclude reject the subsumption, since 7 is not 1.
  - A cardinality on the super side failed the same way: `≥2 e`, `=1 e`, `=2 e` and `≥3 e` were each read as "has some e-value", so `C ⊑ hasValue(d, 7)` gave `C ⊑ E` from `DataExactCardinality(1 e) ⊑ E`. This happened even with no real sub-property, since the hierarchy is closed reflexively.
  - **Fix:** the shortcut now fires only when Y is `DataSomeValuesFrom(e rdfs:Literal)` or `DataMinCardinality(1 e)`. Every other form is compared by the lowering. Same values, contained ranges, the same datatype, an enumeration within its datatype, and `≥2 d` against `≥2 e` are still derived.
  - **ORE:** 197 pool files use `SubDataPropertyOf`, and 191 of them parse (6 fail on IRI syntax). On those 191, the converted axioms are unchanged, and the remaining shortcut adds nothing that a build without it lacks.
- **A wedge decide with no deadline no longer enumerates every `≤n` partition after a
  stalled one (#580): `RUSTDL_WEDGE_PARTITION_STALL_STOP`, default ON, `=0` reverts.**
  #569 made the partition search stop at a deadline; without one, a leaf that returned
  `Stalled` (depth bound, step cap, a churn stop) let the enumeration go on through every
  remaining partition. Each leaf can open a nested enumeration one depth level down, so
  the #569 graph (`{a} ⊑ ≤100 s⁻` over a growing witness chain) never returned. Now, in a
  decide with no deadline, the first `Stalled` leaf restores and ends its enumeration
  with `Stalled` (never `Sat`), and every enclosing level stops on its stalled child:
  one leaf per depth level instead of all of them (`≤3` at depth 3: 3 leaves against
  2,954). A stalled child already rules out `Unsat`, so only a later `Sat` is given up.
  The classify pair wedge and label oracle fall through to the main tableau on it. Query
  consistency (`RUSTDL_QUERY_LAZY_CONSISTENCY_MS=0`) and classify's consistency fallback
  report it as undetermined instead. A decide with a deadline is not touched. The stop
  was not reached on any real ontology measured: at the CLI's defaults, 566 ORE files
  (the #620 samples, 57 cut at 32 s) and 9 curated ontologies ran 39 partition
  enumerations, 9 of them on ORE, with no leaf stalling before its deadline; on the 8
  files that enumerate, deadline-free runs never had a stalled leaf either. What remains
  on the #569 graph is the engine's own regrowth of the witness chain at every level,
  quadratic in depth: 43 CPU-s at depth 16, 160 at 32, 633 at 64 (see
  `docs/known-limitations/wedge-deadline-free-witness-regrowth.md`).
- **A `DataOneOf` value now meets the same datatype's ranges and points (#556).** `a : ∃d.{1}` with `¬d(a, 1)` read consistent on every path, and HermiT and Konclude both say it is inconsistent. The cause: `DataOneOf` lowers to an enumeration `DKey` bucket, while a `NegativeDataPropertyAssertion`, a `DataPropertyAssertion`, `DataHasValue` and facet restrictions lower to the range bucket of the same datatype. Only disjointness was seeded across the two (#42 item 2), never subsumption, so `C ⊑ ∃d.{3}` did not give `C ⊑ ∃d.[3,3]` either.
  - Conversion now seeds `enumeration ⊑ range` when every member lies in the range, and `range ⊑ enumeration` when the range is finite and every value in it is a member. This covers integer, decimal, float, double, date and dateTime.
  - Zero is left out of the IEEE edges, because the buckets merge `-0` and `+0` and HermiT keeps them apart.
  - **Facet literals must be of the restricted datatype.** `xsd:float maxInclusive "0.1"^^xsd:double` was read as the float 0.1, which is a different number. That gave false subsumptions for `DataHasValue` on main, and the new edges would have extended them to `DataOneOf`. Such a restriction is outside OWL 2 DL (HermiT rejects it). It is now dropped and reported in `dropped`. `xsd:decimal` still accepts integer-family literals. No ORE file has one (text census over the 1,920 pool files, 19 of which have any `DatatypeRestriction`).
  - A residual stays: excluding *every* member of a multi-member enumeration needs case reasoning (`{1,2} ⊑ {1} ⊔ {2}`), which an edge between two keys cannot express (pinned `#[ignore]`d).
  - ORE: 7 of the 1,920 files carry a numeric `DataOneOf` and gain 1–12 told edges each. On the six that finish, `classify --pair-timeout-ms 1000` is content-identical across arms (2 runs per arm).
- **An unresolved `Import` is counted as dropped, and the property and individual surfaces read `dropped` (#579).**
  - Nothing resolves imports, yet an `Import(<…>)` was skipped as metadata: a pure-EL file importing anything read `completeness_guaranteed: true` with `dropped: {}` and no warning. Each `Import` is now recorded as `Import: unsupported axiom (unresolved import)`, so every claim that reads `dropped` turns false, the CLI warns, and **`verify-el` now exits 3 (`Unresolved`) on such a file, where it said `verified` (exit 0)**. Python's `class_expression_*` functions now emit `DroppedAxiomsWarning` (and raise under `-W error`) on a file with an `Import`. Merge the import closure first and remove the declarations (`docs/known-limitations/imports-are-not-resolved.md`). No ORE pool file has an `Import`.
  - `property-values`: the object half's `incomplete` (documented as a guarantee when `false`) now also reads `dropped`. On `A(?x), B(?y) -> r(?x,?y)` with `A(a)`, `B(b)` it read `false` while missing `r(a,b)` (HermiT entails it). The data half, and the structural `property-hierarchy` and property half of `disjoint`, report a drop as the structural gap `data-dropped-axioms` / `object-dropped-axioms` (and Python's `StructuralGapWarning`).
  - `individuals`: `same_individuals`' `incomplete` reads `dropped` (its seed is complete only for converted axioms: `-> sameAs(c, e)` was missed with `incomplete: false`); `different_individuals`' stays a cut flag.
  - `individuals --json`, `property-values --json`, `disjoint --json` and `property-hierarchy --json` gain a `dropped` block, as `classify --json` has (no `schema_version` bump).
  - Visible follow-on changes. On a file with an `Import` (other drops already did this): `disjoint`'s class-half `incomplete` turns `true`, since it follows `completeness_guaranteed`, so Python `disjoint_classes` warns; `classify --saturation-only` prints its under-approximation note. On a file with any dropped axiom: Python `same_individuals` and `object_property_values` emit `IncompleteQueryWarning`. The `incomplete` warnings of `individuals`, `property-values` and `disjoint`, and Python's `IncompleteQueryWarning` text, now name dropped axioms as a cause.
  - `justify`, `prove`, `repair`, `diagnose` and `report` warn too since #619 (below).
  - Answers do not change.
- **`justify`, `prove`, `repair`, `diagnose` and `report` warn about dropped axioms (#619).** Every other reasoning command warned when conversion dropped content (an unresolved `Import`, a SWRL rule, `HasKey`, …); these explanation surfaces did not, so a justification, proof, repair or unsatisfiable class that needed a dropped axiom went missing without a hint.
  - Each now prints a stderr warning naming what the drop can cost there. For a repair, it may not break the entailment in the full ontology, or may not be minimal. "Sound under-approximation" is false for those.
  - `justify --json` and `prove --json` carry a `dropped` block (additive in schema v1). With a drop, `enumeration_complete` is `false`.
  - The text `repair` and the `report` footer claim completeness only "w.r.t. the converted ontology".
  - The `report` HTML shows a dropped-axioms banner and a universal-role banner. The universal-role banner is not masked on an inconsistent KB, whose repairs rest on negative answers.
  - `diagnose` says its "consistent" and "coherent" lines hold over the converted ontology when axioms were dropped.
  - **No byte prefilter for the universal-role flag any more:** the five commands, the role-level commands (`property-values`, `property-hierarchy`, `disjoint`, `individuals`, `realize --properties`), Python's `universal_role_ordinary(path)` and `PreparedOntology` now take it from a conversion. A prefix that cuts inside `topObjectProperty` (`Prefix(t:=<…owl#top>)` with `t:ObjectProperty`) hid it before.
  - **The role-level flag counts a property disjointness with a universal member again**, as #624 defined it:
    - in the CLI's role-level commands, which now take drops and both flags from one conversion;
    - in Python (#623's `conversion_notes` used the older two-case formula).

    Python's role-level functions now take that flag too: the property-value, property-hierarchy, property-disjointness and same/different-individual functions and the property materializers. Before, only `object_property_values` and `materialize_inferred_property_assertions` did.
- **The wedge fires nominal-target generators first (#570): `RUSTDL_WEDGE_NOMINAL_GEN_FIRST`, default ON, `=0` reverts.**
  - **What changed.** A deferred generating clause whose target is a nominal, or a class that implies one through the told clauses (including per-pair extras), fires before ordinary generators. The node it builds then merges into the nominal's node first, so the other generators find the nominal's successors as witnesses instead of building nodes that merge away later.
  - **Effect.** Under the old FIFO order, the r-cycle `ABox` form churned: three nodes built and merged per fixpoint. That is the shape #564 and #620 bound.
  - **Scope.** Only the order of deferred clauses changes: every one still fires, and the verdicts do not depend on the order.
  - **s570b two-arm sweep** (1,920 ORE files, main against the PR):
    - 1,754 files are identical, with no `consistent`, unsat or equivalence change;
    - CPU on the files both arms finished: −0.30%;
    - MISSED net: FP 0, MISSED 0;
    - the outcome flips and `ore_ont_12698` were rechecked serially and are timing noise.
  - **Termination** under the new default rests on that classify sweep (no ok → DNF). `realize` and the per-pair entry points were not swept.
- **A wedge decide with no deadline no longer loops in the #376 re-fire pass (#620):
  `RUSTDL_WEDGE_REFIRE_BOUND`, default ON, `=0` reverts.** The #564 merge-churn guard
  reads one Horn fixpoint at a time. Under a generation order that fires ordinary
  generators before the nominal-target one (a #570 sabotage), the r-cycle `ABox` form
  instead ran the re-fire loop in `run_reseed_net` as thousands of short fixpoints, each
  building three nodes and merging them away, and an unbounded `classify` ran 13 h on
  one core. In a decide with no deadline, that loop now keeps its own churn baseline
  and stops with `Stalled` (never `Sat`) when it churns as #564 means across its
  passes (after 44 passes there; counted in `wedge_merge_churn_stops`), or after 1,024
  passes. Over the 448 ORE ontologies with a nominal at the CLI's defaults, every one of
  the 46,267 such loops ran a single pass. This loop had no bound on its iterations. One more same-depth recursion,
  the search's unit-force step, is not bounded by this change; a review probe did not
  make it loop. The search itself can still be exponential. A decide with a deadline is not touched, so
  budgeted runs, the CLI's default among them, are unchanged. On a 150-file ORE sample
  at the CLI's defaults no wedge decide ran without a deadline. 138 finished, and 12
  were cut at 32 s, so those 12 were observed only until the cut. The same instrument
  reported 4 on a run with no deadline. The shipped (FIFO) order did not hit the loop.
- **The universal role's meaning is stated where it needs no new symbol (#543, part 2: "S+F").** Part 1 flagged every semantic use of `owl:topObjectProperty`. Now conversion adds an axiom, recorded as built-in, that states the universal-role meaning of each use below. Every added axiom holds in every model under the Direct Semantics (`top` is `Δ × Δ`). These uses now answer right and are no longer flagged:
  - `∃top.⊤`, `∃top.{a}`, and `∃top.D` / `≥1 top.D` where D has a told instance (a `ClassAssertion`, also through told sub-classes), which are `⊤`;
  - `∀top.⊥`, and `∀top.¬D` / `≤0 top.D` with D as above, which are `⊥`;
  - `Self(top)`, which is `⊤`;
  - `Domain(top, C)` and `Range(top, C)`, which give `⊤ ⊑ C`;
  - `Irreflexive(top)` and `Asymmetric(top)`, which give `⊤ ⊑ ⊥`;
  - `Disjoint(top, r)`, which empties `r` (and with two universal members gives `⊤ ⊑ ⊥`).

  The same applies to properties above top. For example, `D(a)`, `C(b)` and `∃top.D ⊑ E` now give `⊤ ⊑ E` and `E(b)`, which HermiT confirms.
  - **Still flagged:** `∃top.D` where D may be empty, other `∀` restrictions, cardinalities, `Functional(top)`, chain legs, the data top, and properties also used as data properties.
  - **Role-level surfaces** keep the flag after a property-disjointness fold.
  - **Citation.** `prove` cites the licensing source axiom of a conditional fold.
  - **Rollback:** `RUSTDL_UNIVERSAL_ROLE_FOLD=0` restores part 1. Default ON; it reaches no ORE ontology.
- **`justify` no longer claims minimality it cannot prove on the saturation-only oracle (#584 item 3).** For an `inconsistent` query (and `subclass owl:Thing owl:Nothing`, canonicalised to it) whose clash the `ABox` saturator detects, every subset probe uses that saturator, whose "not refuted" is no consistency proof. `QuickXplain` could then keep an axiom a smaller subset does without, and the result read `minimal: true`: on a 7-axiom `Horn` fixture the justification had all 7 axioms, while 5 of them are already inconsistent (`RUSTDL_JUSTIFY_SAT_ORACLE=0` finds the 5). Such justifications now read `minimal: false` (`Justification::minimal_guaranteed`), and so do `prove --json`'s `justification_minimal` on an inconsistent KB and `repair`'s `complete`. **This is the default path for `justify inconsistent`: the minimality claim is now off for every inconsistency the saturator detects.** Under `--all` the same search can prune a branch that holds another justification, so `justify --json --all` now reports `enumeration_complete: false` there (new `JustifyOutcome::saturation_oracle`); a two-clash fixture found 1 justification by default and 2 with `RUSTDL_JUSTIFY_SAT_ORACLE=0`. `repair`'s output now states its completeness on the "no verifiable axiom removal found" path too. The sets themselves are unchanged and still valid. The ledger gains a section on justification minimality: on named `SubClassOf` / `Unsatisfiable` queries the claim rests on the deadline-free main tableau deciding every "not entailed", which is why `Horn` stays admitted.
- **`verify-el` no longer reports a false "violated" on `⊤ ⊑ ∃u.⊤`, `∃u.⊤ ⊑ E` (#611).** The model's ⊤ floor (what every element must carry) read only asserted `⊤ ⊑ C` axioms, so a `⊤ ⊑ E` that the closure derived but no axiom states left the `∃u.⊤` witness unlabelled, and `∃u.⊤ ⊑ E` read as violated on it. The floor now also takes what the closure derives of an arbitrary element (a fresh probe class, saturated with the ontology). It comes from the closure under test, so a closure that misses a ⊤-super is still reported.
- **The Protégé plugin warns on realize's remaining signals, on `wedge_abox_blind`, and keeps a `NoVerdict` result (#616).**
  - **Realize** now warns, worded as the CLI's notes:
    - `no_verdict`;
    - a decision-depth cut (`depth_capped`), apart from a deadline or node-cap cut;
    - `witness_prune_may_drop` with its reasons;
    - `direct_types_unverified`, with the remedy the CLI gives (it reads the same `RUSTDL_*` settings from Protégé's environment).

    It reads `dropped` but does not warn on it again: classify, which always runs first, already did.
  - **Classify** warns on `wedge_abox_blind`. That field is near-universal on input with both a nominal and an `ABox`, so the warning is common there. On `no_verdict_pairs` it gives one warning, which takes the place of the budget-cut INCOMPLETE warning: no budget cut those probes, and the JSON does not say how many other pairs were cut.
  - **Exit 3:** rustdl prints its JSON and then exits 3 on a `NoVerdict` (likely a reasoner bug, #449). The plugin used to fail the whole classify or realize on that exit. It now keeps that result, whose answers are sound, and warns. Exit 3 is accepted only with that surface's complete JSON and its `NoVerdict` field set; anything else fails as before.
  - **Not yet covered:** `property-hierarchy`, `disjoint`, `individuals` and `property-values` still fail on their exit 3.
- **The Protégé plugin warns on `dropped`, `universal_role_ordinary` and undetermined consistency (#610).** It read only the cut signals, so an ontology with axioms rustdl left out (`HasKey`, SWRL rules, …) or a universal-role use looked complete. `classify` now warns on `dropped` (kinds and counts), `universal_role_ordinary`, `consistency_undetermined`, and on `relies_on_trusted_consistency` when the consistency wedge's model is of a KB weaker by refused or deferred clauses (trust alone is set on almost every ontology and is not warned on). The other surfaces (realize, which had no warnings, property hierarchy, disjointness, individuals, property values) warn on their `incomplete`, `universal_role_ordinary` and, where they report it, `consistency_undetermined`.
- **Where rustdl reads the universal role as an ordinary property, it now says so (#543, part 1).** `owl:topObjectProperty` is an ordinary role to every engine. That is sound for positive answers, but it misses entailments of `Δ × Δ`, and the misses went unflagged. For example, `⊤ ⊑ ∃r.D` with `∃owl:topObjectProperty.D ⊑ ⊥` is inconsistent (HermiT), yet `consistent` said consistent and `classify --json` said `completeness_guaranteed: true`. `C ⊑ D` with `∃top.D ⊑ E` entails `C ⊑ E`, which `classify` missed under the same guarantee.
  - **Detection.** Conversion detects a *semantic* use of a universal role: `owl:topObjectProperty`, any property above it, and `owl:topDataProperty` outside the super-property position.
    - Semantic: inside a class expression, domain or range, `Functional`, `InverseFunctional`, `Irreflexive`, `Asymmetric`, a property disjointness, or a chain leg into an ordinary property.
    - Inert (`Δ × Δ` satisfies them): `r ⊑ top` (the only use in the ORE pool), a positive `top(a, b)`, `Transitive`, `Reflexive`, `Symmetric`, equivalence and inverse within the universal roles, and #539's built-ins.
  - **Effect.** A semantic use voids `completeness_guaranteed` (condition 9) on `classify` and the expression queries. `explain` drops its "closure is complete" claim, and `verify-el` turns `Verified` into `Unresolved`.
  - **Where it shows.** The field `universal_role_ordinary` is in every `--json` output that reports `dropped` or a consistency trust. Every command that warns about dropped axioms also prints one stderr note, as do `justify`, `repair`, `prove`, `diagnose` and `report`. Python raises `UniversalRoleWarning` from every path-taking function, and has `Classification.universal_role_ordinary` and `rustdl.universal_role_ordinary(path)`.
  - **Role-level surfaces.** `property-values`, `realize --properties` and their Python counterparts also flag a property above top, because it relates every pair of individuals and they do not list those pairs.
  - **What stays the same.** Answers and routes are unchanged, and so are exit codes except `verify-el`'s (`Verified` becomes `Unresolved`, exit 3, as with a dropped axiom). A proved inconsistency masks the flag on `classify` and `consistent` (and Python `classify` / `is_consistent`). `owl:topDataProperty` in any position but a super-property is a use (`topData ⊑ bottomData` is inconsistent and no #539 built-in covers it). Implementing the universal role is part 2.
- **`realize` says what may decide an unverified direct type (#583).** When #388's check of two co-listed direct types is cut (or does not run), `realize` lists both and sets `direct_types_unverified`, but did not say why or what helps. On #510 C's pigeonhole with `a : X` and `a : Y` told, `X ⊑ Y` is entailed but cut at the default budget, so `Y` stayed a direct type; `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=60000` decides it. The text warning now names the remedy for each cause (a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or `RUSTDL_MAX_NODES` after a deadline or node-cap cut; `=0` after a decision-depth cut; the check is off under `RUSTDL_REALIZE_VERIFY_DIRECT=0` or `--saturation-only`; no advice after a likely-bug NoVerdict or when the checks already ran deadline-free), and `realize --json` gains `direct_types_depth_capped` (`Realization::direct_types_depth_capped`). No answer changes; `types` was never affected.
- **`--saturation-only` says that it is an under-approximation (#539).** `realize --saturation-only` printed `types: []` for every individual of `r(a,b)`, `¬r(a,b)` (inconsistent by both HermiT and Konclude) with exit 0, nothing on stderr and every JSON flag `false`, so a consumer could not tell it from a full `realize`. `classify --saturation-only --json` read `consistent: true` with `consistency_undetermined: false` on the same file. Now:
  - `realize --json` has a `saturation_only` field (`true` under the flag);
  - `classify --saturation-only` sets `consistency_undetermined` whenever the input is not pure EL and the closure found no clash, since nothing else checked consistency (on pure EL the saturator decides it, as on the default path, modulo #543: `owl:topObjectProperty` is still an ordinary role);
  - `realize`, `instances`, `subclass` / `instance` (on a "no") and `classify` (when `completeness_guaranteed` is false) print one stderr note under `--saturation-only`.
  The answers themselves are unchanged. The bottom-role rows of #539 were fixed by #545.
- **`classify --json`'s `trusted_sat_refutations` counts every verdict taken on a trusted wedge `Sat` (#568).** It counted only per-pair refutations, and returned 0 on any ontology labelled `Horn`, on the premise that the Horn fixpoint is complete, which #124 had already refuted. It also left out the label-cache prunes and the classes the unsat probe took as satisfiable from their wedge label. So on the #564 shape with `RUSTDL_CLASSIFY_WEDGE_IF_BOUND=0`, `classify` called an unsatisfiable class satisfiable while `trusted_sat_refutations` read 0 and `incomplete` false. It now sums per-pair refutations, label-cache prunes, snapshot-replay refutations and wedge-`Sat` class verdicts, in every fragment; PureEl still reads 0, because no wedge runs there. **The number is larger than before on most non-EL ontologies** (label prunes dominate): at the default budget it reads 971 on `ro`, about 119,255 on `sio` and about 2,623 on `pizza`, against 164, 336–343 and 102–103 on main `22a69b81` (the per-pair channel, which is unchanged). Answers are unchanged. The label channels are not gated by `RUSTDL_HYPERTABLEAU_TRUST_SAT`; to verify everything, set it to `0` together with `RUSTDL_LABEL_HEURISTIC=0`.
  - New `ClassificationStats` fields `wedge_unsat_probe_hits` and `wedge_sat_probe_hits`. `saturation_unsat_hits` now counts only the EL saturator, as its doc said; the top-down driver used to add the wedge label verdicts to it. The trace line reads `# satisfiability probes: saturation=… wedge_unsat=… wedge_sat=… tableau=…`, and the trusted-Sat trace line names each component.
- **`prove --json` cites source axioms as written, so the Protégé plugin no longer rejects valid proofs as "possible fabrication" (#586).** A proof's `axioms` were conversion's stored form reverse-rendered: `ObjectHasValue` came back as `∃r.{a}`, `owl:Thing` as `ObjectIntersectionOf()`, an exact cardinality as `≥ ⊓ ≤`, `ObjectOneOf(:a :b)` as a union of singletons, `InverseFunctional(r⁻)` as `Functional(r)`, a data-property axiom as its object-role lowering, a long property chain as pieces through `urn:rustdl-aux-role:` roles, `X ⊑ ¬Y` and `(X ⊔ Y) ⊑ D` as their rewrites. Each cited axiom is now traced back to the source component it came from (`owl_dl_core::provenance`) and rendered as written. An axiom a later conversion pass built (e.g. a datatype seed edge) has no source form: it is listed under a new per-step `derived_axioms`, never `axioms`. The plugin refuses a proof with a `derived_axioms` or `builtin_axioms` (#539) step, with a message, instead of showing that step with a premise missing (it used to drop `builtin_axioms` silently). Text-mode `prove` still prints the internal form.
- **Proofs cite an inverse-role axiom with its inverse (#529).** `convert_back` rendered `r⁻` as `r`, so `prove --json` could cite `ObjectPropertyRange(:r :C)` for the ontology's `ObjectPropertyRange(ObjectInverseOf(:r) :C)`: an axiom not in the ontology, which the Protégé plugin takes literally. Every role position now keeps its polarity, and an internal `InverseObjectProperties` with an inverse operand is written as its equivalent axiom. A proof still cites the axiom as conversion stored it, which is not always as written (`InverseFunctionalObjectProperty(ObjectInverseOf(:r))` is stored as `FunctionalObjectProperty(:r)`). Output only: no answer changes.
- **`sat`, `subclass` and `explain` see `DisjointObjectProperties` with an inverse operand
  (#534).** `Disjoint(r, s⁻)` forbids `r(a,b) ∧ s(b,a)`. The disjoint-role pairs the main
  tableau and `abox_check` P9 check carried no polarity, so every pair with an inverse operand
  was skipped. `classify` found those clashes through the wedge, whose clauses were already
  signed, while the per-query surface (decided on the main tableau) answered `sat` / `no`, and
  on an inconsistent `ABox` the #428 guard said nothing. The pairs are now signed, with the first
  operand forward (`Disjoint(r⁻, s)` is `(r, s⁻)`, and `Disjoint(r, r⁻)` is asymmetry). The
  tableau checks each pair from both endpoints, and P9 matches `r(a,b)` with `s(b,a)` for a mixed
  pair. `classify` with the wedge off (`RUSTDL_HYPERTABLEAU=0`) decides on the same tableau and
  now finds these too. On the eight role-polarity fuzz cases recorded for #534, `sat` now agrees
  with `classify` on all 57 class queries (41 disagreed). Forward-only pairs are collected and
  checked as before; no ORE ontology has an inverse operand in `DisjointObjectProperties`. API:
  `TableauContext::declare_disjoint_role_pair` and `disjoint_role_pairs()` take and return
  signed `Role`s instead of `RoleId`s.
- **SWRL rules are counted in `dropped` (#557).** Conversion skipped each `DLSafeRule` as if it were an annotation, so a ruled ontology reported an empty `dropped` and no stderr warning, and the completeness claims stayed on: `completeness_guaranteed: true` on `classify --json` and the expression queries, while missing what the rules entail (with `A(?x) -> B(?x)` and `A(a)`, `instances-expr B` returned nothing and claimed completeness). Each rule is now counted as `"Rule: unsupported axiom (SWRL)"`, as the README already said. Answers are unchanged: rules are still not reasoned with. What changes on an ontology with a rule (RO has 25):
  - The `--json` outputs that carry a `dropped` block (`classify`, `realize`, `consistent`) report the rules there, without a stderr warning. The text modes, and the commands whose JSON has no `dropped` block (the expression queries, `disjoint`, `verify-el`), print the stderr warning.
  - Every completeness claim that reads `dropped` turns false: `completeness_guaranteed` on `classify --json` and the expression queries. `classify --saturation-only` (and Python's `classify(saturation_only=True)`) now reads `dropped` at all; before, it reported `dropped: {}` and `completeness_guaranteed: true` even for a `HasKey`.
  - On a pure-EL input with a rule: `verify-el` exits 3 instead of 0, `disjoint --json` reports `incomplete: true`, and `explain` says the closure is "NOT complete for the input" instead of "closure is complete".
- **The documented meaning of `incomplete` (#574).** `classify --json`'s field docs, `docs/json-schema.md` and Python's `Classification.complete` said it meant only "a deadline fired". The code sets it for any cut class pair or per-class unsat probe: a deadline, the node cap, the decision-depth limit, a #462 `NoVerdict` or a bound-the-tail skip. The docs now say that; the behaviour is unchanged.
- **The Protégé plugin's INCOMPLETE warning no longer says "some class pairs timed out" (#574 follow-up).** It now says the pairs were cut without a verdict (a time budget, the node cap or the search-depth limit), as `incomplete` means. The remaining doc comments and test messages that said "a deadline fired" are corrected too.
- **`sat` no longer answers `unknown` (NoVerdict) on a satisfiable label propagation about 2,000+ levels deep (#562).** With `InverseFunctional(r)`, `Cᵢ ⊑ ∃r.Cᵢ₊₁` and `E ⊑ ∀r⁻.E`, `E` climbs the chain against the saturation's node order, about two passes per level. At depth 3,000 that used up the 4,096 passes the deterministic saturation allows per search frame, and the #475 stall reported "likely a reasoner bug". The default cap now counts only passes that create, merge, prune or re-parent nodes. A pass that only adds labels and edges is free, and it is still bounded, because it must add a label. A livelock still meets the cap. **`RUSTDL_TABLEAU_SATURATE_ITERS` changes meaning:** a positive value set in the environment counts *every* pass, as before, so `=1` still forces the stall and `=4096` restores the old default exactly. Runs that never reached the cap are unchanged.
- **The NN cascade's cost on deep chains with a nominal elsewhere (#563).** #555's guard memo was rebuilt after every trail record, so a label climbing a counted chain re-walked the chain below each node: 1.0 against 0.3 CPU-s at depth 2,000. The walk is now skipped while no node on the trail carries a nominal. The memo also survives checkpoints, stable marks and labels the guard never reads (anything but a `≤`, a nominal, or the complement of a `≤` filler). The guard's answers are unchanged. Its debug differential now checks the memoised walk against an independent from-scratch walk.
- **The main tableau follows the SHOIQ NN-rule's cascade (#555; `RUSTDL_NN_CASCADE`, default ON, `=0` reverts).** The #362 nominal block guard looked one edge away from a nominal. With `Q ⊑ ≥2 r.A`, `A ⊑ ∃t.B`, `B ⊑ ∃s⁻.{a}`, `Functional(s)`, `InverseFunctional(t)`, the second `A` was blocked by the first, so `a` saw one `B` and the `≤1 t⁻` that merges the two `A`s never fired. `consistent` on the main tableau (`RUSTDL_WEDGE_CONSISTENCY=0`, or wherever the wedge does not decide) said consistent with `relies_on_trusted_consistency: false`, and `sat` / `subclass` missed `Q ⊑ ⊥`. A node the guard treats as a nominal's `≤`-witness now acts as a nominal for its tree parent, so the guard climbs the tree to the `A`s. It only refuses blocking and defers generation; it adds no label, edge or clash. The guard's answer is memoised per trail generation and the walk is iterative, so a deep inverse-functional chain costs each node once per generation; a pool without nominals skips it. HermiT confirms every new verdict (Konclude calls the reproducer consistent, which is wrong).

## [0.4.44] — 2026-11-17

Release engineering only: the reasoner code is identical to 0.4.43.

### Changed
- **The macOS arm64 release builds run on `macos-15`** (`release-cli.yml`, `release-python.yml`). GitHub rejected the `macos-14` runner configuration at once ("The configuration 'macos-14-arm64-us-default' is not supported"). That cancelled 0.4.43's CLI and Python release workflows after their other builds had passed, so **0.4.43 shipped to crates.io only**: no GitHub Release (binaries, Protégé plugin) and no PyPI wheels. 0.4.44 is the same code on every channel. The targets are unchanged (`aarch64-apple-darwin`, wheel arch `arm64`).
- **`release-python.yml`'s PyPI publish and GitHub Release jobs now run only on a tag**, as `release-cli.yml`'s publish steps already did. A `workflow_dispatch` on a branch is now a build-only dry run, where before it would have gone on to publish the branch's version to PyPI.

### Known issues (carried forward from 0.4.43; the code is the same)
- **`ore_ont_12698`-shaped inputs: at the default per-pair budget, `classify` can return a few fewer subsumptions than 0.4.42.** The losses are typically 1–8 pairs, and 55 in one run of 12. The answer is signalled `incomplete: true` and was complete at `--pair-timeout-ms 1000` (one run per binary). There is no false positive and no verdict change.
  - On `ore_ont_12698` (126,743 entailed pairs), 0.4.42 reaches the complete closure in 14 of 18 runs (it loses 1–7 pairs in the other 4). 0.4.43 reaches it in 0 of 12.
  - Bisected over the main pins to the range #481–#484. On the release binary, `RUSTDL_WEDGE_GENERATE_LAST=0` (#483, #465 part B) restores the complete closure in 4 of 9 runs, while `RUSTDL_NOMINAL_MERGE_PRUNE=0` (#484) does not (0 of 6). So #465 B's generate-last order under the default per-pair deadline is the identified contributor. The restoration is partial (4 of 9, against 14 of 18 for 0.4.42), the samples are small, and a second contributor is not excluded.
  - Tracked as a follow-up.

## [0.4.43] — 2026-11-16

### Known issues
- **`ore_ont_12698`-shaped inputs: at the default per-pair budget, `classify` can return a few fewer subsumptions than 0.4.42.** The losses are typically 1–8 pairs, and 55 in one run of 12. The answer is signalled `incomplete: true` and was complete at `--pair-timeout-ms 1000` (one run per binary). There is no false positive and no verdict change.
  - On `ore_ont_12698` (126,743 entailed pairs), 0.4.42 reaches the complete closure in 14 of 18 runs (it loses 1–7 pairs in the other 4). 0.4.43 reaches it in 0 of 12.
  - Bisected over the main pins to the range #481–#484. On the release binary, `RUSTDL_WEDGE_GENERATE_LAST=0` (#483, #465 part B) restores the complete closure in 4 of 9 runs, while `RUSTDL_NOMINAL_MERGE_PRUNE=0` (#484) does not (0 of 6). So #465 B's generate-last order under the default per-pair deadline is the identified contributor. The restoration is partial (4 of 9, against 14 of 18 for 0.4.42), the samples are small, and a second contributor is not excluded.
  - Tracked as a follow-up.

### Added
- **The per-query gate has a wine arm (#490).** Before #490, every per-query call on wine ran
  past the cap. `per_query_answers_on_wine_finish_and_match_both_oracles` (ignored, ~2
  core-hours) runs `sat` on all 137 classes and `subclass` + `explain` on 50 seeded pairs both
  oracles refute (237 calls), under a 60 CPU-s cap. Unlike the other arms, a give-up fails it, as
  do a wrong answer and an error; the failure message says to recheck a give-up serially first.
  It asks no entailed pair and wine has no unsatisfiable class, so it cannot see a MISS. The
  oracles must agree on every class, so a drifted oracle cannot shrink it.
  - On main 0a87ebc3: 237 calls, 0 FP, 0 MISS, 0 give-ups, 0 errors; about 7,300 CPU-s in all
    (two runs), about 31 s per call. The slowest call, `sat ShellfishCourse`, took 39.6 CPU-s.
  - Sabotage: with `RUSTDL_MERGE_EXACT_DEPS=0`, `sat` on `Zinfandel` hits the cap and the arm
    goes red.
  - `RUSTDL_PQ_GATE_ONLY=<substring>` keeps only the wine calls whose description contains it,
    for a cheap sabotage or a recheck; such a run prints "PARTIAL RUN, not a pin".
  - Where `/proc` exists, each call's CPU time is read and the slowest call is printed.
  - Each call now carries its own CPU cap; the wall backstop is four times the cap, at least
    120 s. The refuted-pair sampler is shared; the pizza / ro / sulo calls are unchanged (2,095
    / 690 / 221).
- **A per-query arm for the false-positive gate (#505).** `per_pair_fp_gate.rs` reaches the
  per-pair surface only through `classify` with `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`. The
  commands take another route (no per-pair deadline, the per-query consistency step, the seeded
  ABox, a query wedge that only proves), and #76 and #498 got past the gate on it.
  `crates/owl-dl-cli/tests/per_query_fp_gate.rs` runs the `rustdl` binary itself, one subprocess
  per call under a 30 CPU-s cap, and judges each answer against both Konclude and HermiT. A
  false positive, a crash or an error exit fails it; MISSes and give-ups are reported. A stray
  `RUSTDL_*` variable fails it unless `RUSTDL_PQ_GATE_ALLOW_ENV=1`.
  - In CI: #498's `c5e` / `q5` and #76's five-axiom synthetic (23 calls). Reverting #504 turns 16
    calls red; `RUSTDL_MAX_CHOICE_POINT=0 RUSTDL_MAX_TRIAL_MERGE=0` turns the #76 pair red.
  - Ignored, on pizza v2, ro and sulo: `sat` on every class, and `subclass` + `explain` on every
    pair both oracles entail and an equal seeded sample of pairs both refute (3,006 calls, a few
    minutes of wall time on 8 cores). On main b3c0f7f6: 0 FP, 0 MISS, 0 give-ups. Wine has
    its own arm since #490 (above).
  - `scripts/hermit-oracle.sh` generates the HermiT oracles (`ontologies/real/hermit/`).
- **The #369 lazy consistency check reports a stall of its own probe as #462's signal (#493,
  part 2).** After a positive answer the query surfaces check that the KB is consistent. Two of
  that check's probes are main-tableau probes, and a stall in either (#475) used to fold silently
  into `consistency_undetermined`:
  - the #344 data-counting verify of the consistency wedge's `Sat`;
  - the bounded main-tableau tail, which since #492 runs by default on a KB with no individual.

  Now:
  - The answer stands, and `consistency_undetermined` is set **with** the result's `no_verdict`.
    `incomplete` is not set: the answer was decided.
  - The command adds #449's "likely a reasoner bug" note, and **exits 3**.
  - A decision-depth cut there stays plain "undetermined".
  - A verify stall skips the tail, which is the same probe and would stall again.
  - Both caches keep the flag, so a second check on the same prepared ontology reports it too.
  - **CLI:** `sat`, `subclass`, `explain`, `instance` (on a "yes"), `instances`, `sat-expr`,
    `subclass-expr`, `instances-expr`, `individuals` and `property-values`. **Behaviour change:**
    such a positive answer now exits 3 with the note, where it exited 0 with only the
    consistency-undetermined warning.
  - **Python:** the `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`,
    `class_expression_satisfiable` and `class_expression_entailed_subclass` natives gain a
    trailing `no_verdict`. Their wrappers emit `IncompleteQueryWarning` with the #449 text and
    still return the answer. The last two also gain the `no_verdict` that #462 set on a
    `NoVerdict`-defaulted answer but never passed to Python.
  - **Rust API:** `QueryStats::no_verdict`. **`QueryStats` is now `#[non_exhaustive]`.** Only
    this crate builds it by literal, so outside the crate this is a one-time break: a struct
    literal of it no longer compiles; use `Default` and set fields. Later fields will not break it
    again.
  - The light route's opt-in tail (`RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1`) reports its stall the
    same way for `sat`, `subclass`, `explain`, `sat-expr` and `subclass-expr`.
  - **Not covered:**
    - the property materializers and property-disjointness queries, which keep only
      `consistency_undetermined` from that tail;
    - `prove`, whose lazy check only reports a witnessed inconsistency.

    Both are documented in `docs/known-limitations/tbox-only-inconsistency-light-route.md`.
  - Harness: `cross-command-laws.py` reads "answer + note + exit 3" as that answer with
    `no_verdict`, not a give-up. `perquery.py` reports it as R7.8, a finding. `routes.py`'s R6.2
    accepts `consistency_undetermined` as the give-up slot.
- **`realize` and the instance queries keep their output on a likely-bug `NoVerdict` and report
  it (#493).** An instance probe or a #388 direct-types check that ended in `NoVerdict` on an
  internal limit (#449: a probe with no deadline, or one whose saturation stalled, #475) is now
  reported like the other commands' (#462/#471/#475), and a plain depth cut stays a cut.
  - `realize --json` and `instances-expr --json` gain `no_verdict` (no `schema_version` bump).
    `realize`'s also covers its own classification's `no_verdict_pairs` and the probes on
    anonymous individuals; `incomplete` is set with it.
  - `realize`, `instances` and `instances-expr` print their output, then #449's note, and exit 3.
    With `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` (no deadline) they used to fail with no output.
  - **`instance` output change:** on a likely-bug "no" it prints `unknown` with #449's note
    (not the probe-cut warning), exit 3. A deadline-free one did this already; a budgeted stall
    used to print the probe-cut warning.
  - Rust API:
    - new: `Realization::no_verdict()`, `CeInstances::no_verdict()`, and the fields
      `InstanceFlags::no_verdict` and `ExistentialSuccessorFlags::no_verdict`;
    - `InstanceFlags` is `#[non_exhaustive]`, but `ExistentialSuccessorFlags` is not: a struct
      literal of it without `..Default::default()` must add the field;
    - the flagless `is_instance_of`, `instances_of` and `materialize_existential_successors`
      still return `Err(NoVerdict)`, now for a stall too.
  - **Python API change:** `realize`, `instances_of`, `class_expression_instances`,
    `materialize_inferred_class_assertions` and `materialize_existential_successors` now
    **return their result and emit `IncompleteQueryWarning`** with the "likely a reasoner bug"
    text, where a deadline-free `NoVerdict` used to **raise** `RustdlError`. `is_instance_of`
    still raises on a likely-bug "no" (and now on a budgeted stall too, where it returned
    `False` with a warning).
  - `justify`'s instance oracle maps the new flag to its existing `no_verdict` answer.
  - Not covered: the pseudo-model witness build (a stall there only disables the prune) and
    the #369 lazy consistency check (the rest of #493, after #492).
- **A budgeted probe whose saturation stalled now reports #462's `no_verdict` signal (#475).**
  Before, a `NoVerdict` on a probe with a deadline could be either a saturation stall (the
  #437 livelock kind, a likely bug) or the routine decision-depth cut (#288), so #462 reported
  neither. The tableau now latches a stall where the deterministic saturation runs out of
  iterations (`RUSTDL_TABLEAU_SATURATE_ITERS`). Its four deadline exits also return `Stalled`
  and are not latched.
  - Default `classify` (and `--n2-classify`), `disjoint`, `individuals`, `property-values`
    and `consistent` (its bounded wedge-route fall-through and the #344 data-counting check)
    report a stalled budgeted probe like a deadline-free one: the `no_verdict` /
    `no_verdict_pairs` field, the "likely a reasoner bug" note, and exit 3.
  - A real depth cut stays a cut: `depth_capped_pairs`, no note, the same exit code. PMD
    core's 9 cut unsat probes are unchanged.
  - A stall wins over a later early abandon or deadline (`map_depth_limit`).
  - Public bounded APIs: `is_consistent_with_timeout`, and `is_class_satisfiable_with_timeout`
    for `⊤`, now return `Err(NoVerdict)` for a stall that a deadline followed, where they
    used to return `Ok(None)`.
  - In `consistent`'s fall-through, a stall is reported only when the ABox components do
    not witness an inconsistency: a witnessed inconsistency is a verdict, and wins. On an
    ABox that splits into several components, the stall therefore surfaces only after the
    component retry, up to `RUSTDL_CONSISTENCY_COMPONENTS_MS`.
  - Not covered:
    - `realize` / `instances-expr`, which have no `no_verdict` field;
    - the #401 seeded probe, where a stall is traced only;
    - the ABox-components batches;
    - the consistency wedge's own step cap;
    - the #369 lazy query-consistency check, which folds a stall into
      `consistency_undetermined`.
- **The EL lowering reports what it drops, and CI asserts it drops nothing on certified
  inputs (layer 2 of the pure-EL guard; #440 is layer 1).** Every D10-class bug so far (the
  `∃r.⊥` filler, `And(..) ⊑ ∃R.B`, the SWEET domain trigger, #110, #119, #435, #436) was a
  construct the fast-path gate certified and the lowering silently turned into no rule.
  - `owl_dl_saturation::unlowered`: 13 sites (12 since #445) record a construct the lowering drops, or
    weakens to `∃r.⊤`, after every fallback. They sit in the callers, so a helper that
    degrades is caught too. With no recorder installed, a site costs one relaxed atomic load:
    `classify --json` is byte-identical on the curated set and the 1000 `el_guaranteed` cases,
    and galen and go-basic wall is unchanged (interleaved, five rounds).
  - `owl_dl_reasoner::certified_unlowered` (doc-hidden) keeps the records that contradict the
    gate `classify` dispatches on, or `realize`'s, and `rustdl unlowered <file>` (hidden)
    prints them as JSON.
  - Tests: one `+`/`-` pair per site; `el_unlowered_guard.rs` checks every tracked `.ofn`
    fixture (261; 113 certified); `el_generated_guard.rs` checks the 300 frozen cases.
    Sabotaging the D10 bot filler, #439's `⊤` arm or #114's domain heads turns them red.
  - Found on main: `⊤ ⊑ ∃r.B` loses the `∃` under `completeness_guaranteed: true`
    (Konclude and HermiT agree). It is reported, pinned by a test, and left for its own fix
    (since fixed, #445).
- **classify, realize, justify, repair and diagnose report a consistency that rests on the
  consistency wedge's `Sat` alone (#429).** #392 made `consistent` report this as
  `relies_on_trusted_consistency`. These surfaces reached the same trust decision and said
  nothing. Each now reports the same field: a trust decision, not a give-up, never set beside an
  inconsistency, and never changing a verdict or an exit code.
  - `ClassificationStats::relies_on_trusted_consistency` and `classify --json`: set by the
    inconsistency pre-check's wedge `Sat`, or by the consistency probe's wedge layer, and
    cleared when the probe's main tableau finds a model. It is also condition 8 of
    `completeness_guaranteed()`, which cannot fail beside `PureEl` today (PureEl names no
    individual, so the wedge never runs there).
  - `Realization::relies_on_trusted_consistency()` and `realize --json`, copied from that
    classification. `ExistentialSuccessorFlags` carries it too.
  - `JustifyOutcome::relies_on_trusted_consistency`, `Repairs::relies_on_trusted_consistency`
    and `justify --json`: an oracle call answered "not entailed" on a trusted `Sat` (#392's
    check or #401's lent consistency). A not-entailed result then rests on it; a
    justification's minimality, or a repair, may rest on it.
  - `Diagnosis::relies_on_trusted_consistency`.
  - CLI: one stderr note on each command; stdout is unchanged. Python:
    `Classification.relies_on_trusted_consistency`, plus `TrustedConsistencyWarning` from
    `classify`, `classify_bytes`, `realize`, the `materialize_*` functions over them,
    `justify`, `justify_all`, `PreparedOntology.justify*`, `repair` and `diagnose`.
- **A probe cut by the tableau's search-depth limit is reported as one, not as a timeout
  (#288).** A bounded main-tableau probe stops at `MAX_SEARCH_DEPTH` (256) decision levels,
  directly or through early-abandon. No per-pair budget recovers such a probe, yet the
  INCOMPLETE banner said it "hit the N ms per-pair timeout", and the Python warning said it
  "exceeded the timeout". On the PMD core ontology, all 9 cut probes at 100, 300 and 1000 ms
  were of this kind.
  - New `ClassificationStats::depth_capped_pairs` (Rust) and
    `Classification.depth_capped_pairs` (Python): the part of `timed_out_pairs` cut by the
    depth limit. `owl_dl_reasoner::MAX_SEARCH_DEPTH` is now public.
  - The CLI banner and the Python warning report these on their own line: a larger
    `--pair-timeout-ms` does not help, and the unbounded run has a far larger limit but may not
    terminate. With no depth-capped probe, both are unchanged. No verdict changes.
  - Plus a regression guard for #382's fix of #288: `sat PMD_0010100` on core3, a 15-axiom
    excerpt of PMD core, must answer within 10 s. It answers in ~0.01 s, against ~34 s with
    `RUSTDL_MAX_FIRST=0 RUSTDL_TOP_FILLER=0`.
- **The expression, property and materialize queries catch an inconsistency their pre-checks
  miss (#369 follow-up).** `sat-expr`, `subclass-expr`, the `materialize_*` property functions
  (object/data assertions, sub-property axioms), `property-values` and the property
  disjointness queries now run #419's lazy consistency check after a positive answer
  ("unsatisfiable", "subsumed", or non-empty), and error as `Inconsistent` (exit 1) when the
  consistency wedge finds a clash.
  - They hold no prepared ontology, so the check builds the wedge straight from the converted
    ontology: no saturation, no full prepare. A tableau-answered expression and
    `property-values` reuse the one they built. Each expression query now converts once.
  - Its wedge budget is `RUSTDL_QUERY_LAZY_CONSISTENCY_MS` (default 2000); #419's surfaces keep
    `RUSTDL_CONSISTENCY_FALLBACK_MS` (10 000). On 1,054 ORE files no answer was lost to a 30 s
    cap. At classify's 12 s, 7 `subclass-expr` answers were.
  - Undetermined is reported as `consistency_undetermined`:
    - Rust: `CeVerdict::consistency_undetermined()`, `ObjectPropertyValues` /
      `DataPropertyValues` accessors, and new `materialize_*_reporting` /
      `disjoint_*_properties_reporting` functions returning `(rows, flag)`;
    - CLI: `--json` (`sat-expr`, `subclass-expr`, `property-values`, `disjoint`) and a stderr
      warning;
    - Python: `ConsistencyUndeterminedWarning`.
  - An ontology with no individual in an `ABox` assertion (data property assertions do not
    count) and no nominal is not checked or flagged: the wedge needs a seed, and run unseeded
    it would test the first class, which is unsound. `materialize_existential_successors`
    is not wired, since its `realize` already errors.
  - `consistency_fallback_ms` and `lazy_query_consistency_ms` are public, pinned in
    `flag_defaults.rs`.
- **The instance and individuals queries catch an inconsistency their pre-checks miss (#369).**
  `instance`, `instances`, `instances-expr` and `individuals` checked consistency only with
  cheap pre-checks. On a KB only the consistency wedge or the tableau finds inconsistent (a
  TBox-only individual that cannot exist; an asserted `∃r.E` with `E` unsatisfiable by case
  split) they returned the vacuous answers of an inconsistent KB: every membership, every
  sameness. After a POSITIVE answer they now settle consistency once with the wedge (#401's
  cached verdict, on the ontology the probes already prepared) and error as `Inconsistent`
  (exit 1) when it finds a clash. A negative answer costs nothing.
  - When the wedge leaves consistency undetermined, the answer is kept and reported as
    `consistency_undetermined`: Rust `InstanceFlags` (which replaces the `bool` in
    `is_instance_of_reporting` / `instances_of_reporting`, a library API change) and the
    accessors on `SameIndividuals`, `DifferentIndividuals` and `CeInstances`; a `--json`
    field (`individuals`, `instances-expr`) and one stderr warning in the CLI; Python
    `ConsistencyUndeterminedWarning`.
  - `RUSTDL_QUERY_LAZY_CONSISTENCY=0` reverts (`=report` only logs).
    `RUSTDL_QUERY_LAZY_CONSISTENCY_TAIL=1` also runs `consistent`'s bounded main-tableau
    probe when the wedge is undetermined. It is off by default: on the ORE pool it ran 82
    times, found no inconsistency the wedge had not, and took about 90% of the check's wall
    time.
  - `sat-expr`, `subclass-expr`, `materialize_*` and `property-values` are unchanged. They
    hold no prepared ontology, so the check would newly cost a full prepare (23 of 1,054
    `subclass-expr` answers lost to a 30 s cap); a follow-up prices them together.
- **`consistent` reports a verdict that rests on the wedge's trust (#392).** By default
  `consistent` accepts the consistency wedge's `Sat` without a main-tableau model, and the
  wedge is not proven complete: it missed clashes in #290 and #376. That `consistent` was
  indistinguishable from a verified one. It now sets `QueryStats::relies_on_trusted_consistency`
  (the #401 flag, with the same meaning) from `is_consistent_with_stats`. CLI: a
  `consistent --json` field and one stderr note in both modes. Python: `is_consistent` emits
  `TrustedConsistencyWarning`. It is not a give-up: stdout stays `consistent`, `incomplete` stays
  false and the exit code stays 0. `RUSTDL_WEDGE_CONSISTENCY=0` decides on the main tableau
  instead. `docs/json-schema.md` now lists every `consistent --json` field.
- **`witness_prune_may_drop` on `realize`: when the pseudo-model prune may have dropped a
  type (#387).** Off the saturation fast path, `realize` answers most "not a type" pairs from
  one witness model instead of a probe. That witness is a pre-model when its search chose a
  disjunct or merge, so an entailed type can be absent from it, and nothing said so:
  `witness_prune_active` is true on almost every off-fragment ontology with individuals, and
  Python reported nothing. The new flag is set when the prune ran AND its witness has a known
  reason to lack a type: the search branched, the clausifier deferred axioms, the matcher
  refused clauses, the #137 re-seed net is off (`RUSTDL_RESEED_VERIFY=0` or
  `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0`), or `RUSTDL_INVERSE_FUNC_MAX=0`. `false` means
  no known reason for loss, not a guarantee. Rust: `Realization::witness_prune_may_drop()`,
  `witness_prune_reasons()` (`WitnessPruneReasons`), and
  `ExistentialSuccessorFlags::witness_prune_may_drop`. CLI: `realize --json` fields
  `witness_prune_may_drop` and `witness_prune_reasons`, and one stderr line in text mode.
  Python: `WitnessPruneWarning` from `realize`, `materialize_inferred_class_assertions` and
  `materialize_existential_successors`. A re-run of the 2026-08-22 bake-off over 1,146 ABox ORE
  ontologies found no lost type: the 8 old losers no longer lose any, and of 308 prune-active
  ontologies 154 were measured with the prune off (134 of 222 with the flag false, 20 of 86 with
  it true), none losing or gaining a type.
- **`direct_types_unverified` on `realize` (#388).** `realize` derives each individual's
  most-specific types from a class hierarchy that can cut a pair or trust a wedge `Sat`, so a
  missed subsumption could leave a superclass listed beside its subclass, with nothing said.
  The new field is set when some individual has two most-specific types whose subsumption is
  left undecided. Every listed type is still a genuine type. It is separate from `incomplete`
  (a type may be missing) and from `witness_prune_active`. Rust:
  `Realization::direct_types_unverified()`; CLI: a `realize --json` field and one stderr line;
  Python: `DirectTypesUnverifiedWarning` from `realize`, a sibling of `IncompleteQueryWarning`.
- **`structural_gaps` on the structural property surfaces (#389, #390).** `property-hierarchy`,
  the property half of `disjoint` and the data half of `property-values` read told axioms and
  never probe the reasoner, yet reported `incomplete: false`. They now list, in a separate
  `structural_gaps` field, the constructs present in the ontology that they ignore and that can
  entail a relation they would report: for example a counting bound over a sub-property, a
  nominal-bounded range, a reflexive chain, class-level disjointness over constrained
  properties, a property provably empty, or an individual equality the KB forces. An empty
  list means none of these routes occurs, not that the answer is complete. `incomplete` keeps
  its meaning (a deadline cut a probe). Rust: `property_structural_gaps(&onto)`. Text mode
  prints one stderr warning. Python: `StructuralGapWarning`, a sibling of
  `IncompleteQueryWarning` (no budget was cut), from the five query functions and the three
  matching `materialize_inferred_*` ones.
- **Python `Classification.completeness_guaranteed` (#363).** The same value as the Rust
  `Classification::completeness_guaranteed()` and the `classify --json` field. Python had only
  `complete`, which says no pair timed out and nothing more: an ontology outside pure EL, or one
  with a dropped axiom, reads `complete is True` while completeness is not guaranteed. `complete`
  is unchanged.
- **Completeness guarantee ledger, `docs/assurance/completeness-guarantee-ledger.md` (#363).** One
  row per condition of the guarantee, with its source issue, the field that reports it on each
  surface and the test that pins it. `ClassificationStats::completeness_guaranteed()` now holds
  the predicate (the `Classification` method delegates), and a table test shows each condition on
  its own voids the guarantee.
- **Query-surface ledger, `docs/assurance/query-surface-ledger.md` (#363 A2).** For every query
  surface other than `classify`: how a probe can give up, and how the give-up reaches Rust, CLI
  and Python callers. Gaps that are not give-ups are filed as #387–#392.

### Fixed
- **`owl:bottomObjectProperty` / `owl:bottomDataProperty` are empty, and a universal role told empty or negatively asserted is a contradiction (#539, #545).** The IR read the four built-in property IRIs as ordinary roles. So `C ⊑ ∃owl:bottomObjectProperty.D` classified `C` satisfiable with `completeness_guaranteed: true`. `r ⊑ owl:bottomObjectProperty` with `r(a, b)` read consistent, and `realize` / `instance` gave a definite wrong answer. Conversion now adds axioms that hold in every interpretation, and every engine applies them through its existing role-hierarchy machinery:
  - `∃b.⊤ ⊑ ⊥` for each bottom role mentioned;
  - `⊤ ⊑ ⊥` when `owl:topObjectProperty` (or a role above it) is told empty, or an assertion on such a role is negated.

  The pure-EL certification is unchanged and now true.
  - `owl:topDataProperty` is not treated as universal: OWL 2 DL allows it only as a super-property, and both oracles call `topData ⊑ bottomData` consistent.
  - The added axioms are recorded in `InternalOntology::builtin` and are never cited as the user's. `prove` labels them, `prove --json` lists them under a new `builtin_axioms` field, and `verify-el` labels a violation on one.
  - Konclude 0.7 calls the bottom-role ABox cases and the told-empty universal roles consistent; HermiT and the Direct Semantics say inconsistent.
  - ORE reach: 0. No ORE file mentions a bottom role, and every top-property use in the pool is the inert `r ⊑ top`.
  - Still open: `owl:topObjectProperty`'s universal semantics otherwise (#539, #543).
- **The wedge no longer spends its deadline on an open nominal disjunction (#480).** A node that carries `C` with `C ⊑ {a} ⊔ {b}` used to build its successors before the search picked a disjunct. The pick then moved the node into a nominal, the successors had to be re-matched, and the loop could run to the deadline: generated case 939's consistency wedge returned `Stalled`, and the inconsistency pre-check fell back to the main tableau. With `RUSTDL_WEDGE_NOMINAL_DISJUNCTION_WAIT` (default ON, `=0` reverts), generation at such a node is **parked**, and the clause is re-tested whenever the fixpoint goes quiet.
  - **Soundness.** A leaf rule makes sure no `Sat` is reached while a clause is parked: it falls back to #465 B's order and fires the clause. Its `park_leaf_fallback` counter is 0 on every census file.
  - **Where it parks.** Only in the incremental fixpoint with the #137 net, which is every production engine by default. The non-incremental drain never parks, since it has no net to re-fire a blocked-then-unblocked node's clause (Fable).
  - **Evidence:**
    - census: 0 search-statistics differences on the 2,800 non-parking files;
    - the 1,920-ontology sweep: 0 content changes, CPU −0.69%;
    - the MISSED net: FP 0;
    - the #430 M2 realize identity: 0 DIFFER on 206 files;
    - the one realize rescue (ore_ont_9540): 0 FP against HermiT, with its misses signalled;
    - wine per-query FP gate: 0 FP.
  - **#404.** `ore_ont_9540` classifies in 2.4 CPU-s instead of 33.6 at the default budget, and 3.3 instead of 2,603.5 at `--pair-timeout-ms 1000`, with identical rows. The wedge now decides its consistency, so `relies_on_trusted_consistency: true` and `trusted_sat_refutations: 2` (both were off before) carry the usual `trust_sat` caveat.
- **The operands of n-ary axioms are read as a set (#538).** horned-owl keeps them as a list,
  and rustdl read a repeat as a second operand. `DifferentIndividuals(:a :a)` became `a ≠ a`:
  the ontology was reported inconsistent (both Konclude and HermiT say consistent).
  `DisjointDataProperties(:p :p)` plus one `p` value also became inconsistent. The property
  surfaces reported a sub-role of `r` disjoint from `r` for `DisjointObjectProperties(:r :r)`
  (and `(r, r)` with `RUSTDL_PROPERTY_DISJOINT_DOWN=0`), with a false empty-property gap.
  `DisjointClasses(:C :C)` made `C` unsat, and `DisjointUnion(:D :C :C)` made `C` and `D`
  unsat. The OWL 2 Structural Specification (§2.1) makes these operands a set, so a repeat
  says nothing.
  - **One definition for every reader:** `owl_dl_core::set_operands` removes an operand
    structurally equal to an earlier one. "Structurally equal" compares the operands of nested
    `ObjectIntersectionOf` / `ObjectUnionOf` / `*OneOf` / data ranges as sets; operands that
    only denote the same thing (`A` and `A ⊓ owl:Thing`, `"1"` and `"01"`) stay apart.
    `convert_ontology` canonicalises every component before it converts them, and every module
    whose answer depends on how many operands a raw horned-owl axiom has (the data-axiom pass,
    property disjointness, the property gaps and closure, the individual and told-∃ scans, the
    laconic splitter) goes through `set_operands::components`. The raw readers left as they
    are (`class_expr_query`, `diagnose`, `oracle_diff`, `justify`'s locality scan) are blind to
    multiplicity.
  - An axiom left with one operand says nothing; its entities stay in the signature. A
    one-member `DisjointUnion(D, C)` is lowered to `D ≡ C`.
  - **The property gaps** read `ObjectOneOf(:a :a)` as the singleton `{a}` (its
    `data-derived-equality` gap was missing) and `DataOneOf("1" "1")` as a single value. A
    one-operand axiom is no longer a gap source: `Disjoint(r r)` with a sub-role raised
    `object-disjoint-inheritance` on the told arm, and a one-operand `DisjointClasses`,
    `DisjointUnion`, `DifferentIndividuals`, `SameIndividual` or `EquivalentClasses({a})` could
    raise `object-class-constraint` or the data-value gaps.
  - **`collapsed_operands {axioms, vacuous}`** in `classify --json` and `consistent --json`,
    on `ClassificationStats` and on the Python `Classification`, plus a stderr note, so a caller
    reading the operands as a list can see what changed. It is not `dropped` and never affects
    `completeness_guaranteed`.
  - `justify same a a` keeps its answer (entailed, no axioms) through a guard; queries keep their
    pairwise reading (`different a a` asks `a ≠ a`, `disjoint C C` asks whether `C` is unsat).
  - **Collapsing is the safe direction under either reading:** under the set reading the old
    answers were false positives; under a list reading collapsing only loses positives, and
    `collapsed_operands` shows it.
  - With `RUSTDL_DATA_PROPERTIES=0`, `DisjointDataProperties` is still dropped (and counted in
    `dropped`) whatever its operands, as before.
  - **For oracle comparisons:** both Konclude and HermiT keep the repeats on `DisjointClasses` and
    `DisjointUnion` (they say `C` unsat for `DisjointClasses(:C :C)`), so a MISSED net shows these
    as rustdl-only misses BY DESIGN. Do not "fix" them back. No ORE file has a repeated operand
    (0 of the 906 readable files that contain one of these kinds), so the corpus nets are not
    affected.
- **realize, instance, instances and instances-expr no longer take an ABox made inconsistent by a
  `NegativeObjectPropertyAssertion` as consistent (#536).** Their saturation fast route admitted
  negative object property assertions and then ignored them. So `r(a, b)` with `¬r(a, b)` (or the
  same edge derived through a sub-role, role equivalence, transitivity or a chain) got a definite
  `no` from `instance` and empty types from `realize`, with exit 0 and no signal. The fast route
  now seeds `¬r(a, b)` as `{a} ⊓ ∃r.{b} ⊑ ⊥` over its individuals' stand-ins, and every such
  ontology is refused as inconsistent; a negative assertion on `owl:topObjectProperty` is
  contradicted outright. Every fixture is adjudicated by HermiT and Konclude.
- **An inverse-role property assertion no longer types the wrong individuals (#526).**
  `ObjectPropertyAssertion(ObjectInverseOf(r) a b)` is the edge `r(b, a)`, but the told-class
  fast path shared by every instance check gave `a` the domain of `r` and `b` its range. That
  covers `instance`, `instances`, `realize`, the class-expression instance queries and the
  instance check inside `justify`. The answers were false positives: on the full path, a `yes`
  that skipped the tableau probe; on the saturation-only path, the only answer. The edge is now normalised to the named role first.
  Every fixture is adjudicated by HermiT and Konclude.
- **Consistent ontologies with inverse-role domains, ranges or functional roles are no longer
  reported inconsistent (#527, #528).** The told-ABox consistency pre-check (`abox_check`), which
  `consistent`, `classify` and `realize` rely on, read an inverse role as its named role in three
  passes. A false inconsistency then made `classify` mark every class unsatisfiable:
  - `ObjectPropertyDomain(ObjectInverseOf(r) D)` typed the source of each `r`-edge instead of its
    target, and `ObjectPropertyRange(ObjectInverseOf(r) D)` the target instead of the source;
  - `FunctionalObjectProperty(ObjectInverseOf(r))` (= `InverseFunctional(r)`) merged two
    `r`-successors of one individual. The false merge also reached the asymmetric/irreflexive
    pass;
  - the functional-role existential collapse read `∃r⁻.Q` as `∃r.Q`.

  Each now keeps the role's polarity. The other role-consuming passes were checked with the same
  `r⁻` canaries and were already correct. Every fixture is adjudicated by HermiT and Konclude.
- **`justify`, `repair` and `report` answer queries whose class or individual has no
  `Declaration` (#520).** Before, the search aborted with "class IRI not in ontology" or
  "individual IRI not in ontology" whenever it tested a subset of the axioms that left the
  entity out. No ORE file declares its individuals, so this was every entailed `instance`
  query there.
  - **The fix:** the search declares the query's looked-up entities for the duration of the
    query: the classes of `instance`, `subclass`, `equivalent` and `unsat`, and `instance`'s
    individual. Declarations are non-logical, so a subset treats a missing entity as the fresh
    symbol it is. For example, `⊤ ⊑ Y` alone now justifies `a : Y`.
  - **Covered:** `justify`, `justify --all`, `repair` and `report`, the API
    (`find_*_justification*`, `find_repairs*`, laconic, `PreparedJustifier`) and Python.
  - **Unchanged:** the other query kinds (property assertions, sub/equivalent/disjoint
    properties, `disjoint`, `same`, `different` and the data-property kinds) never failed
    this way. A fully declared ontology takes the same path as before.
  - **User-visible change:** an entity that is in the ontology but outside the query's
    ⊥-module (no axiom connects it to the query) used to fail with "… IRI not in ontology"
    even on a non-entailed query. It now answers "not entailed". An IRI the ontology does not
    have as that kind (a typo, a property used as a class, a class used as an individual) is
    still that error, in the same order: an `instance` query reports its class first, a
    `subclass` query its sub. The order is now judged against the full ontology. If the class is
    outside the ⊥-module but in the ontology and the individual is a typo, the error now names
    the individual; main named the class.
- **`realize` no longer races a 1 s wall-clock budget for its pseudo-model witness, which made
  `ore_ont_5695` flip between a one-minute and a 20-minute-plus run (#430).** Realize's pseudo-model witness (the model whose types let it skip most per-pair
  `{a} ⊓ ¬C` probes) was built in a second wedge run under a 1000 ms wall-clock budget. On
  `ore_ont_5695` that run took 565–1,069 ms, so whether a run had a witness was a race: with it,
  about 55 CPU-s; without it, every pair was probed with the whole ABox (4,102-node graphs),
  past 20 minutes. Realize now takes the model classify's inconsistency pre-check already built
  (route 2, the ABox-seeded wedge, under its 3–12 s budget), and builds its own as before only
  when the pre-check left none.
  - The race moves rather than disappears: it now sits at the pre-check's 3–12 s budget, with
    3–12× the headroom on 5695. A file whose pre-check finishes near that budget can still get a
    witness in one run and not the next; in the census four do (`Sat` at 9.0–11.8 s of 12 s), and
    one of them (15536) took no model in a later run. Files with no pre-check model keep the
    1 s race.
  - Same clause set, same engine, same input; the pre-check's run lifts the `horn_fixpoint` step
    cap under its deadline (#257). That changes when a drain stops, not what a step derives, but
    on a branching input it can reach a different completion than the capped build would, which
    `witness_prune_reasons` reports as `branched` (and `witness_prune_may_drop` as `true`). Only a
    `Sat` model is taken; `witness_prune_active` / `witness_prune_may_drop` and the reasons come
    from the run whose labels are used.
  - Not taken where the ontology counts data values (#344): the wedge's `Sat` skips that count.
    Realize then builds its own witness as before (whose `Sat` skips it too, as today).
  - A witness whose length differs from the individual count is now dropped in release builds
    too, rather than only asserted in debug builds; a dropped pre-check model falls back to
    realize's own build, and `RUSTDL_TRACE` says so.
  - `RUSTDL_REALIZE_WITNESS_FROM_PRECHECK` (default on, `=0` reverts) is pinned in
    `flag_defaults.rs`. `RUSTDL_PSEUDO_MODEL_WITNESS_MS` now governs only the fallback build.
    Plain `classify` is unchanged: only realize asks for the model.
  - M0 census over 1,144 ORE ABox files (probe pin, witness budget 30 s): the pre-check gives a
    model where the 1 s witness does not on 41 files, 7 on the timing cliff (witness 1.2–3.5 s)
    and 34 where the witness stops at the step cap. Realize takes it on 39 of them; on the other
    2 (6132, 9899) the data-count rule keeps today's build, so they keep the race. 18 more files
    had a witness at 0.3–1 s, so they were exposed to the race too.
  - `ore_ont_5695`, 12 runs in 4 parallel lanes: 0 stalls (main stalled in 6 of 12 under the
    same layout), and the output equals main's finished-mode output in every run. Interleaved
    with main given a 30 s witness budget (so main always finishes), the cost is the same
    (median 63.78 vs 63.70 CPU-s).
  - Two-arm sweep over the same 1,144 files (120 s CPU cap): 0 changed type sets on the 820
    files both arms finish; aggregate CPU 0.998× main, no file over 1.5× and +1 s; 4 files
    finish only with the change (253, 6020, 7188, 13078), none only without it. Rechecked
    serially (one core, 240 s, 3 reps, alternating order), those 4 still finish only with the
    change, the 9 cliff-prone files both arms finish give the same output in every rep, and
    `ore_ont_6272`, whose two outputs differed in the sweep with `incomplete: true` on both
    sides, gives main's output from both arms in all 3 reps: that difference was a per-pair
    deadline cut under load.
  - Ground truth on the files where the prune now fires for the first time: the witness contains
    every HermiT-entailed type on 30 files (453,758 pairs, 0 gaps); 210 sampled pruned pairs on
    7 more were all refuted by `instance` with the prune off; full realizations equal HermiT on
    6 of the 7 files `realize` finishes, and the seventh's one miss is a per-pair deadline cut
    (`incomplete: true`; found with a 60 s pair budget). On 12 of the 30 the ABox has only 7–20
    named individuals, so that check is thin there; 2 files (4412, 15536) are unchecked.

- **The `≤`-witness scans count a stale neighbour entry as the live individual it stands for
  (#486).** Defence in depth: no input is known to reach it. `max_witnesses` and
  `nominal_max_overfull` counted every neighbour entry raw.
  - A stale entry to a merged node, left beside its live twin (the #38 shape), made one
    individual two witnesses. With the stale node older, keep-older merged the live twin into the
    dead node and left a redirect cycle that `resolve` never leaves (a hang). The nominal guard
    could also read an over-full `≤` and defer generation.
  - The #38 premise, a stale entry on a live node, has been closed at the source since #284
    (rules no longer fire on merged-away nodes). This change guards against it coming back.
  - Both scans now resolve each entry (`TableauContext::live_neighbour`), drop pruned nodes, and
    dedupe.
  - A witness reached only through a stale entry has no live edge to read deps from, so its
    merge or `⊥` rests on every active decision, as #498 does. Too few deps would be a wrong
    back-jump, i.e. a false `unsat`.
  - `apply_max` stops when a merge takes away `node` itself.
  - A debug assertion stops any merge of a redirected node.
- **The wedge refutes a disjunct whose `≤1` clashes as it is asserted (#509).** `≤1 r(.C)`
  arises as the NNF of `¬(≥2 r(.C))` when an equivalence's `≥2 … → C` side is clausified. When the
  search chose that disjunct on a node that already had two `≠` `r`-successors (from a `≥2`), the
  inline #137 merge was refused and returned a clash, and `solve_inner` dropped it, in both the
  branch loop and the Layer A unit-force.
  - The branch searched on with the `≤1` violated. Debug builds panicked at `find_open_at_most`
    ("≤1 violation reached find_open_at_most under inverse_func_merge"; 2 of the 1,350 R7 cases,
    10 calls). In release the #137 leaf net re-found the clash, so no wrong answer is known.
  - With the net off (`RUSTDL_RESEED_VERIFY=0`), the engine returned `Sat` for an unsatisfiable
    root. The white-box `le1_*` tests pin that.
  - Now the branch is refuted on application, with the refusal's deps unioned with the
    disjunct's own (`decision_deps` / `forced_deps`), and the next sibling is tried.
  - New counters `SearchStats::head_clash_refutations` and `reseed_clash_only` (reporting only).
    `reseed_clash_only` counts a #137 net run that found a clash without changing the graph,
    which `reseed_recovered` cannot see; that blindness is why #509 read "the net doesn't fire".
- **Per-query `sat` / `subclass` / `explain` / `sat-expr` finish on wine (#490).** Every per-query
  call on `ontologies/real/wine.ofn` ran past 60 CPU-s, even `sat` on a leaf class, while
  `classify` took 1.5 s. The main tableau never finished completing wine's seeded ABox. The
  search went about 1,388 decisions deep, and hundreds of clashes depended on the whole stack, so
  it could not back-jump and enumerated the bottom choices instead.
  - Two rules made those clashes. An over-full `≤n` with a distinct witness pair took every
    active decision (`mark_distinct` recorded no deps). A refused nominal merge (a node naming an
    individual whose node is marked distinct from it) also took every active decision. Wine has
    `DifferentIndividuals` and four functional roles, so both fire constantly.
  - Fix: `RUSTDL_MERGE_EXACT_DEPS` (#370, merged default-off in #380) is now **default ON**.
    Distinctness marks carry their deps, and the `≤n` merges use them (P4, an exhausted merge
    frame; P7, `apply_max`'s forced merge when a witness pair is distinct). The refused nominal
    merge's `⊥` now rests on its causes: both `Nominal` labels' deps (read where they are, #498)
    and the distinctness mark's deps. With the flag off it keeps every active decision.
  - The #498 fix comes first: with this `⊥` and #498's stale bookkeeping, wine read as
    inconsistent (`min9.ofn`, 9 axioms, in `tests/nominal_assignment_deps.rs`).
  - On the fix: `subclass Wine RedWine` is `no` (29 CPU-s), `sat-expr Wine ⊓ ¬RedWine` is
    `satisfiable` (34 s), `explain` is `no` (30 s), `sat` on a leaf is `sat` (31 s), and wedge-off
    `consistent` is `consistent` (31 s). Wine's per-decision cost remains (about 30 s per call);
    that is a separate lever.
  - The per-query FP gate arm (#505) on pizza, ro and sulo: 0 FP, 0 MISS, 0 give-ups.
  - Tests:
    - `refused_nominal_merge_rests_on_its_causes` is red when either the label deps or the mark
      deps are dropped.
    - The #498 pin `refused_nominal_merge_leaves_the_node_in_place` now checks both settings.
    - `tests/nominal_assignment_deps.rs` gains `k6.ofn` (`⊤ ⊑ {a}`, `M ⊑ ≥2 r`, `p : M ⊔ G`) and an
      exact-deps on/off axis. Dropping the mark's deps turns k6 (false `inconsistent`) and q5's
      `individuals` red end to end.
    - `flag_defaults.rs`.
  - A refused merge in a `≤n` merge frame (believed unreachable) now reports the pair's and the
    mark's deps, not its own decision alone.
  - Evidence (main b3c0f7f6 vs the fix, two pins):
    - **1,920 nominal-bearing ORE files, classify:** 1,778 same content; median CPU fix/main
      1.000. The 3 differences are budget cuts on both arms; on 6333, both arms have 0 FP against
      Konclude. The 2 losses and 1 rescue at the 120 s cap answer on both arms, with identical
      content, in a serial recheck.
    - **R7 laws + oracle, 1,542 generated nominal / functional cases:** 0 violations on either
      arm; all 87,513 per-query answers identical.
    - **MISSED net** (the standing 400, Konclude ∪ HermiT): FP 0, unsat FP 0 on both arms.
      MISSED: main 15, fix 18, all from budget-cut 12698 and 12191. A serial recheck at
      `--pair-timeout-ms 1000` finds 0 on both arms.
    - **#380's 1,800-case fuzz vs HermiT:** 0 disagreements on any arm. The fix decides 3
      cases that main caps.
    - **Gates:** the soundness diff (wine 653 = 653), the per-pair and per-query FP gates, and
      the cross-command laws.
- **Per-query `sat` / `sat-expr` / `subclass` / `explain` no longer give a false `unsat` or a false
  subsumption from a nominal merge (#498).** On `c5e.ofn` and `q5.ofn` (12 and 11 axioms: nominals,
  `∀r.{a}`, two unions), `sat E` answered `unsat` and `subclass E Zb` answered `yes`. `consistent`
  with `RUSTDL_WEDGE_CONSISTENCY=0` answered `inconsistent`. `individuals` reported non-entailed
  different pairs (five on c5e, seven on q5, and all five individuals in one same-group), and
  `sat-expr "{m} and {p}"` (and `m`/`q`, `p`/`q`) said unsatisfiable (found by the assurance
  census). HermiT and Konclude both find the ontologies consistent, with `E` satisfiable and under
  `owl:Thing` only. With the wedge off (`RUSTDL_HYPERTABLEAU=0`), `classify` reported both
  ontologies inconsistent. With the wedge on, `classify` and default `consistent` were right, with
  and without `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1` and at a 200 ms or 5 s pair budget. So neither
  the classify net nor the per-pair FP gate (which audits the per-pair path through that classify
  mode) could see it.
  - Since #378 (0ac2fa27, #362's nominal block guard), in no release: v0.4.42 and 0ac2fa27's
    parent answer right, 0ac2fa27 does not, and the guard off on main answers right.
  - `apply_nominal_assignment` loops over a node's `Nominal` labels and merges the node with
    each individual's node. With the guard on, the node folds into the other node, and two
    dep sets came out too narrow:
    - after a *refused* merge (a distinct pair, a `⊥`), the loop moved to the other
      individual's node as if it had merged, so the next nominal merged that wrong node under
      its own label's deps alone (c5e);
    - the label deps were a snapshot taken before the loop, so after an *accepted* merge had
      moved a label and added its deps, the next merge still used the old ones (q5).
    A clash then back-jumped past a decision whose other option is a model. All-active `⊥`
    deps hid both on most inputs.
  - Fix: a refused merge leaves the node and the nominal map where they are; each merge reads
    both `Nominal` labels' deps where the labels are at that moment; a label that is missing
    gives every active decision instead of none. The rule also resolves its node on entry:
    `apply_max` earlier in the same visit can merge the node away (a self-loop witness), and
    reading the dead node's label dropped that merge's deps, the same defect by another route.
  - Tests: four unit pins in `owl-dl-tableau`, one per change, each red under its own sabotage; and
    `tests/nominal_assignment_deps.rs` (c5e, q5 and #490's 9-axiom wine reduction; `sat`,
    `subclass`, `consistent`, `individuals`, nominal `sat-expr` and `classify`; the wedge on and
    off, the guard on and off; all red with main's `rules.rs`). Reverting the snapshot change turns
    q5 red end to end; reverting the refused-merge change is caught by its unit pin (the fresh
    read's fallback then masks c5e).
  - Evidence (main 5e069d48 vs the fix on it, f108a18b):
    - The R7 per-query laws (`scripts/gen/perquery.py`) on the 994 generated cases with an
      individual or a nominal: 56,014 calls, 0 violations and 0 capped on both arms. One answer
      differs: case 1247, which is inconsistent (Konclude, HermiT), where main once said `yes`
      and the fix said `inconsistent`; both are sound.
    - Two-arm `classify` on the 448 nominal-bearing ORE pool files:
      - 412 the same, 33 failing on both arms;
      - 3 one-sided caps at 120 s, which all answer on both arms serially at 300 s;
      - 1 DIFFER (12698), identical on all 6 runs at `--pair-timeout-ms 1000`.
    - CPU is neutral. Serially, on a seeded sample of 20 files with 5 interleaved reps, the
      median is 1.007× main, with ranges overlapping on 19 of 20.
- **`consistent`'s #392 note and the consistency give-up advice named the wrong bound (#497).**
  - The note promised that `RUSTDL_WEDGE_CONSISTENCY=0` decides on the main tableau "bounded by
    `RUSTDL_CONSISTENCY_FALLBACK_MS`". With the wedge off, the main tableau has **no deadline**. On wine
    it does not finish (#490).
  - The run stays unbounded, by decision: it is the only deadline-free main-tableau consistency path
    (`RUSTDL_CONSISTENCY_FALLBACK_MS` has no unbounded value). Several tests use it as their
    HermiT-matching reference, and a bound would turn the hard ontologies into `unknown`.
  - The note now says "with no deadline". It also prints on `sat owl:Thing` / `subclass ⊤ ⊑ ⊥`.
  - The give-up advice of `consistent`, `explain` and the `⊤` queries said only "raise
    `RUSTDL_CONSISTENCY_FALLBACK_MS`". On an ontology with no individual (the default route there) or
    with the wedge off, the give-up is the node cap, never that budget. The advice now names both:
    - the wedge's budgets when the wedge ran;
    - otherwise the node cap (`RUSTDL_MAX_NODES`, or `RUSTDL_QUERY_MAX_NODES` for a single query).
  - Also corrected: the refused-clauses warning ("main tableau, no deadline"), the
    `wedge_consistency_enabled` doc, the fall-through comments (which said that branch "does not
    hang"), `docs/json-schema.md` and the Python `TrustedConsistencyWarning` docstring.
- **Per-query `sat` / `subclass` / `explain` finish when a `≤0 R.C` has to put `¬C` on a
  neighbour that also carries an open disjunction (#485).** On
  `C0 ≡ ≤0 r1.¬C5`, `C5 ≡ ∃r0.(=2 r1.C2)` (generated case 1349, shrunk), `sat C5` never
  finished.
  - The tableau reached `≤0 R.C`'s conclusion `¬C` on each `R`-neighbour only through the
    search's choose rule, which runs after every open disjunction. A `C0` node's
    `r1`-successor therefore opened `C5 ⊔ ∀r0.¬(=2 r1.C2)` before `C5` arrived.
  - #288's `forall_first` made it try the `∀` disjunct first. The choose rule then added
    `C5` anyway, and the subtree under that node could only clash. The search explored it
    again under every combination of the other nodes' choices.
  - With `RUSTDL_FORALL_FIRST=0`, main answers in 0.01 s: the ordering is half the cause.
  - `RUSTDL_MAX_ZERO_FORALL` (default ON, `=0` reverts): `apply_forall` reads a `≤0 R.C`
    label (a non-data body with a registered complement) as `∀R.¬C`. It adds the
    complement to every `R`-neighbour during saturation, with the `∀` rule's deps (the
    label's and the edge's). The disjunction at the neighbour is then never opened.
    - Sound: `≤0 R.C ≡ ∀R.¬C`. The change only removes the choose rule's `C` option, which
      always over-fills the `≤0`.
    - A counter (`max_zero_forall`) counts the conclusions.
    - Rewriting `≤0` in core NNF instead is #488, a measurement question.
  - Reproducer: `sat C5` goes from killed at 20 s to `sat` in 0.00 s of user CPU;
    `subclass C5 C0` goes from no answer to `no`.
  - Per-query laws (`scripts/gen/perquery.py`) on the 24 generated cases where the rule
    fires in `sat` or `classify` (reach: 128 of 2,156 `sat` calls on the 305 cases that can
    hold a `≤0`):
    - 0 violations on either arm.
    - Main capped 2 calls (case 1349) and skipped 48 after them; the fix answers all 50,
      oracle-checked.
    - Median CPU on calls answered the same is 0.996× main.
  - ORE (two-arm `classify` on the 439 pool files that can hold a `≤0`):
    - No answer lost or gained. 423 are the same, 13 fail on both arms, and 3 differ at
      the 120 s cap.
    - The 3 are budget cuts (`incomplete` on main). At `--pair-timeout-ms 1000`, with 3
      interleaved reps, 10019 and 5707 match on every run.
    - 6333 gives no answer within 900 s at 1000 ms on either arm. At the default budget
      its closure varies from run to run on both arms. Over 16 runs per arm (main: both
      builds), main misses 7 to 11 of Konclude's 351 pairs and the fix 7 to 10 (median
      10 on both).
    - Neither arm has a pair outside Konclude's closure in any run on 6333 or 10019.
    - The rule's own counter fires on 6 files (conclusions: 6333 1,287; 6485 136; 10019
      125; 8666 13; 10109 7; 1707 2).
    - Of the other 420 answered files, 64 run the tableau without a conclusion. In the
      remaining 356, no tableau context does any work. The control: with the wedge off,
      two of three such files dump 14,156 and 20,705 contexts.
    - On the 13 files neither arm answers, the count is a lower bound.
    - The other 1,482 pool files cannot reach the rule: outside tests, only an input `≤0`,
      `≥1`, `=0` or `=1` makes a `Max(0, …)`.
  - Ship delta: the sweep's main was 3f85ee41. Against main 815533d4 (after #489 and
    #492), with 5 interleaved reps per arm on the 6 firing files and 5707, each file but
    6333 gives one content over all 10 runs. 6333 varies on both arms, as above, with no
    FP. CPU is 0.88× to 1.03×, with overlapping ranges.
  - CPU: neutral.
    - The median over the files both arms answered (main ≥ 0.5 s, n=249) is 0.992× main.
    - On the 6 files where the rule fires (5 interleaved reps, quiet cores) it is 0.94× to
      1.02×, with overlapping ranges (6333: 70.8 s on both).
  - Tests (`tests/max_zero_forall.rs`). The reproducer runs with the flag on and the wedge
    on and off; every other case runs with the flag on and off and the wedge on and off:
    - the reproducer;
    - 13 unsat classes (direct, sub-role, inverse, `≤0 r.⊤`, complemented, compound and
      union fillers, nominal filler, self-loop, symmetric role, and a `≤0` that arrives
      after the edge);
    - 15 satisfiable ones. Among them are the deps canaries (the label's deps through a
      nominal target, the edge's deps through an inverse) and two role canaries: a
      super-role's edge and the wrong edge direction;
    - subsumptions through the refuted disjunct;
    - ABox consistency.

    A unit test pins the exact deps, the inverse edge, flag off, no complement and data
    ranges. Five sabotages each turn a named test red:
    - "label deps dropped": `label_deps_to_a_nominal`, with a false `A ⊑ X`;
    - "edge deps dropped": `edge_deps_through_an_inverse`, with a false `A ⊑ X`. Fable's
      nominal-target canary for this is inert, because the nominal merge re-adds the
      decision, so it was replaced;
    - "flag ignored": the unit test;
    - "`C` instead of `¬C`": `compound_filler_half_met`;
    - "rule off": the reproducer.
- **A tableau-answered query on an inconsistent KB with no individual now reports the
  inconsistency (#457 residual 2, option A″; `RUSTDL_QUERY_NO_SEED_TAIL`, default on).** With no
  individual the consistency wedge has no seed, so `sat`, `subclass`, `explain`, `prove`,
  `sat-expr`, `subclass-expr` and their library and Python equivalents gave a positive answer
  with no signal. When the main tableau answered (the KB is already prepared), they now run
  `consistent`'s bounded main-tableau check, once per prepared ontology. A proof of
  inconsistency errors `Inconsistent` (`prove`: `kb_inconsistent`); a check cut at
  `RUSTDL_CONSISTENCY_FALLBACK_MS` sets `consistency_undetermined`. A told, saturation or
  query-wedge answer is still not checked: running the check there means preparing the KB just
  for it, which cost +81% CPU over the ORE pool's TBox-only non-EL ontologies and flagged 30 of
  183 of them as undetermined. That gap is documented in
  `docs/known-limitations/tbox-only-inconsistency-light-route.md`. `query_wedge_deadline_cli.rs`
  pinned the silent `yes` and now expects the error.
- **The consistency wedge settles on small consistent KBs whose nodes are bound to a
  nominal (#465, part B; #473's case 00939).** A fresh node that carries `C` with
  `C ⊑ {a}` built its `∃` / `≥n` successors before its `{a}` label merged it into `a`'s
  node. The merge keeps the new node, so each round rebuilt the successors, and the wedge ran
  until `RUSTDL_CONSISTENCY_FALLBACK_MS`; the main tableau then answered. Now, on a pool with
  nominals, a Horn clause that generates waits until the wedge's event worklist is empty
  (`RUSTDL_WEDGE_GENERATE_LAST`, default ON, `=0` reverts). It then re-fires at the node's
  representative, re-matching its body and re-checking witnesses and blocking. #465's case
  01976 and #473's case 00939 (minimised) now decide in ~0.01 CPU-s instead of 10 s. The wedge
  half of #460's merge-first order.
- **The consistency wedge no longer spends its whole budget on the #376 NN-guard check
  (#465, part A).** On a nominal that the NN rule merges into many times, `nn_counted`
  re-read the nominal's dead merged edges once per edge, through union-find chains
  that every merge lengthened. On a 2-axiom input (`C ≡ ∃r.(=3 r.D)`, `C ≡ {a, b}`)
  the wedge stalled at the 10 s budget, so `consistent` and `justify … inconsistent`
  took ~10 s each. Two exact changes: `nn_counted` examines each `(neighbour, role,
  side)` once per node, and `resolve` halves paths. The search is unchanged (every
  wedge counter is identical); that input now decides in ~3.7 CPU-s. The other two
  slow #465 cases are a generate-before-merge loop in the wedge (part B, to follow)
  and case 1457, which #460 fixes.
- **Per-query `sat` / `subclass` / `explain` / `is_subclass_of` finish on small consistent
  SHOIQ KBs whose nominal node kept rebuilding its successors (#460).** A fresh node carrying a
  nominal `{a}` generated its `∃` / `≥` successors in the same rule pass, before
  `apply_nominal_assignment` merged it into `a`'s node. The merge moved each new successor onto
  `a`, which built the next one, without end (`classify` answered the same KBs in 0.25 s).
  - On a pool with nominals, `apply_exists` / `apply_min` now wait while a node carries `{a}`
    and can still merge into `a`'s canonical node. A node marked distinct from that node never
    waits, because its merge is refused. The merge runs later in the same rule block, so no
    node stays deferred.
  - Before generating, a node's label rules (residual GCIs, `and`, concept and nominal rules)
    run to a fixpoint. A nominal reached through a told chain (`C4 ⊑ C7 ⊑ C3 ≡ {a}`) is then on
    the node in time. It ends because each extra round adds a label from the finite pool.
  - Reproducers: min1911 `sat C7` 0.07 CPU-s and min812 `sat C2` 0.04 s (main: past 20 s);
    case 1908 `sat C0` 0.05 s (main: `unknown` after 6.4 s). Case 1457 (one of #465's
    justify-stall cases) answers in 0.70 s, where the main tableau gave up after 10 s.
  - Nominal-bearing ORE files (448, classify): no lost answers or rescues, and median CPU
    0.993× main. Three files differ, all deadline-cut on both arms, and serial rechecks at a
    longer per-pair timeout match on both arms.
  - Per-pair (1,642 ORE queries; 6,763 on generated nominal cases): no lost answers and no
    changed verdicts. 25 generated queries gain an answer, all matching the Konclude ∩ HermiT
    oracle. The 5 one-sided ORE timeouts at the 30 s cap give the same answers on both arms
    when rechecked serially at 180 s.
  - CPU on the nine nominal-bearing ORE files with the most rule passes (ranked by `apply_exists`
    calls; 5 interleaved reps, serial): same content on both arms, and median ratios of
    0.93–1.05 with overlapping ranges.
  - `RUSTDL_NOMINAL_MERGE_FIRST=0` restores the old rule order. `RUSTDL_NOMINAL_FIRST` is
    unchanged.
  - Tests: `nominal_merge_first.rs`:
    - 7 satisfiable cases decided within a deadline;
    - 8 unsatisfiable canaries, run with the flag on and off;
    - non-subsumptions on the reproducers;
    - with the flag off, the old order still hangs.

    Two unit tests pin when a node waits. Six sabotages each turn a named test red, among them
    "always wait", "drop the distinct exclusion" and "drop the label fixpoint".
- **Per-query `sat` / `subclass` / `explain` / `is_subclass_of` finish on SHOIQ KBs where a
  node with an open nominal disjunction kept rebuilding its successors (#473).** #460's fix
  holds back a node bound to one nominal `{a}`. A node carrying `{a2} ⊔ {a0}` is bound to
  neither until the search picks one, so it built its `∃` / `≥` successors first. The search
  then merged it into `a2` or `a0`, the merge moved those successors onto the nominal, and
  each one did the same, without end (generated case 939: `sat C1` never finished; classify
  answered).
  - `RUSTDL_NOMINAL_DISJUNCTION_WAIT` (default ON, `=0` reverts): `apply_exists` / `apply_min`
    wait while the node carries an open `Or` with a nominal disjunct. The wait only defers:
    the search branches on every open `Or` before it answers `Sat`, and picking a disjunct
    closes the `Or`. This is the deferral half of `RUSTDL_NOMINAL_FIRST` (unchanged, default
    OFF), without its search preference, which case 939 does not need.
  - Reproducers: case 939 `sat` C0/C1/C2/C4 and its 3-axiom shrink, a direct
    `C1 ⊑ {a} ⊔ {b}`, and a `≥2` variant answer in under 0.01 s. Main runs to its cap.
  - Nominal-bearing ORE files (448, classify): no lost answers or rescues. Median CPU is
    1.008× main. Two files differ, both deadline-cut on both arms; the wait never fires on
    either, and serial rechecks at `--pair-timeout-ms 1000` match on both arms. The wait fires
    in classify on 3 of the 448 files.
  - Per-pair (1,642 ORE queries; 6,763 on generated nominal cases): no lost answers and no
    changed verdicts. 12 generated queries gain an answer (cases 939, 1646, 306), all matching
    the Konclude ∩ HermiT oracle. The two one-sided ORE results at the 30 s cap (one each
    way, on one file) give the same answers on both arms when rechecked serially at 180 s.
  - CPU on the nine nominal-bearing ORE files with the most rule passes, plus ore_ont_10702,
    where the wait fires most (5 interleaved reps, serial): same content on both arms.
    Median ratios are 0.82–1.04, with a geometric mean of 0.97. The 0.82 (ore_ont_8141) is
    noise: the wait never fires there, and the only change is a label scan.
  - wine, ore_ont_2182 and ore_ont_16481 (`consistent` and `classify`, 5 interleaved reps):
    same content on both arms. Median ratios are 0.95–1.00, except a bimodal 0.69 on
    ore_ont_16481 `classify`, where both arms span 0.77–1.2 s.
  - Tests: `nominal_disjunction_wait.rs`:
    - 5 satisfiable reproducers decided within a deadline;
    - 6 unsatisfiable canaries, run with the flag on and off;
    - a subsumption through a waiting node, with the flag on and off;
    - consistency on the main tableau and through the wedge;
    - with the flag off, the old order still hangs.

    A unit test pins when a node waits. Four sabotages each turn a named test red: "never
    wait", "wait even when the `Or` is closed", "no wait in `apply_min`", and "drop the
    incremental revisit". The last is caught only by the unit test.
- **Per-query `sat` / `subclass` / `explain` / `is_subclass_of` finish on SHOIQ KBs where a
  nominal reached a node only after it had generated, and the merge kept moving those
  successors onto the nominal (#474).** #460 and #473 make a node merge before it generates
  when the nominal is already on it. With `D ⊑ ∃r.E`, `E ⊑ ∀r⁻.{a}` and `D ⊑ ∃s.D`, a `D`
  node gets `{a}` only from its own `r`-successor. The merge into `a`'s node then moved its
  `s`-successor onto `a`. That successor had already generated too, so it did the same,
  until the node cap: `sat D` gave up with no verdict.
  - `RUSTDL_NOMINAL_MERGE_PRUNE` (default ON, `=0` reverts): when a node merges into a
    nominal's canonical node, its blockable subtree is pruned first. This is the SHOIQ
    o-rule's prune, the one #362 runs on a forced `≤` merge. It never applies to a pair
    marked distinct (that merge is refused).
    - The prune only removes facts and writes no deps. The canonical node derives what the
      subtree had derived again, from the labels that move to it.
    - It is trailed with the merge.
    - If the canonical node lies inside the subtree, it is re-rooted, not pruned.
  - Reproducers: shape A, its two-nominal and `≥2` variants answer `sat` in 0.06 CPU-s
    or less, process start included. Main gives `unknown` or runs to its cap. The prune
    also cuts the #460 and #473 loops with their own flags off; their flag-off tests now
    assert the answer with the prune on, and still pin the hang with both off.
  - Soundness evidence (an unsound positive is the risk with any prune):
    - **Oracle differential** on the 556 generated nominal cases (`classify` against the
      Konclude ∩ HermiT cache): 0 FP pairs and 0 FP unsat on both arms. MISSED is
      identical (8 pairs, 3 unsat). Both report all 70 inconsistent KBs.
    - **The per-pair FP gate** (with the #76 synthetic control) and the soundness diff
      (every fixture present VERIFIED; pizza 499=499).
    - **Fable's code review** ran 34 probes on both pins with identical answers: inverse
      chains, chain edges into the pruned node, functional data ranges, transitive `≤1`,
      two nominals on one node, `≤2` choice points and ABox `consistent`.
  - **The MISSED net was not run.** Its Konclude / HermiT closures live on
    `/mnt/um-share-drive`, which is not mounted on the gate host. The substitute is the
    two-arm content comparison against main below (any entailment the change loses shows
    as a DIFFER), plus the oracle differential above.
  - Nominal-bearing ORE files (448, classify): no lost answers or rescues. The prune never
    fires in `classify` on the 423 whose counters run finishes (the other 25 print none).
    Two DIFFERs and two one-sided timeouts (main at 120 s) match on both arms when
    rechecked serially at `--pair-timeout-ms 1000`. Median CPU is 1.000× main.
  - Per-pair (1,642 ORE queries; 6,763 on generated nominal cases): no changed answers.
    - Six one-sided ORE results match on both arms when rechecked serially at 180 s.
      Five were at the 30 s cap.
    - One of them, a lost `unsat`, was a host stall: 0.07 CPU-s in 30 s of wall time, and
      0.11 s `unsat` on both arms on recheck.
    - The generated arm is identical. The prune fires there on 2 of the 556 cases (939
      and 181), which #460 and #473 already answer.
  - CPU: the ten heaviest nominal ORE files in `classify` are 0.993× main (geomean of
    medians, 5 interleaved reps each, all identical content). `wine`, `ore_ont_2182` and
    `ore_ont_16481` run at 0.96–1.01× main in `consistent` and `classify`.
  - Tests: `nominal_merge_prune.rs`:
    - 3 satisfiable reproducers;
    - 13 unsat canaries and 2 satisfiable-after-a-branch ones, with the flag on and off,
      among them:
      - a pruned child needed after a backtrack, in both disjunct orders;
      - merge deps reaching the clash;
      - a clash already in the subtree;
      - the canonical node one and two levels inside the subtree;
      - a nominal source;
      - a refused merge;
    - a subsumption through the rebuilt subtree;
    - consistency on both routes;
    - the flag-off hang.

    A unit test covers prune, no prune and a refused merge. Five sabotages each turn a
    named test red:
    - "no prune";
    - "prune not trailed" (the backtrack canaries);
    - "merge drops its deps" (#460's `nominal_or_free_chain`);
    - "prune even when distinct" (only the unit test: end-to-end the branch closes on
      `⊥` anyway);
    - "prune with the flag off".
- **Every command keeps its output format on a tableau `NoVerdict`, and a deadline-free one is
  reported per result (#462).** After #449, a `NoVerdict` reaching `main` printed a bare `unknown`.
  For a `--json` command that is not JSON.
  - **Commands affected:** `prove`, `justify`, `sat-expr` and `subclass-expr`; `disjoint`,
    `individuals` and `property-values` with `--pair-timeout-ms 0`; `classify --pair-timeout-ms 0`
    and `--n2-classify` (and the library's `classify()` with no budget, which used to return the
    error); and the text commands `repair`, `diagnose` and `report`.
  - **What they do now:** keep their own output, with the give-up slot set (`incomplete`, or
    `status: "unknown"`) and a new field: `no_verdict` (bool), or `no_verdict_pairs` (int) on
    `classify`. `consistent --json` gains `no_verdict` too. The CLI still prints #449's "likely a
    reasoner bug" note and exits 3. Python: `Classification.no_verdict_pairs` and an
    `IncompleteClassificationWarning`.
  - **Meaning: `NoVerdict` on a probe with NO deadline.** On a budgeted probe (`classify`'s default
    pair budget, `disjoint` / `individuals` / `property-values`' default 1000 ms) a `NoVerdict` is
    the routine decision-depth cut (#288). It changes nothing: `incomplete` only, exit 0, as before.
    So PMD core and the ORE depth-cut ontologies are unaffected.
  - **Budgeted probes in the n² driver:** a `NoVerdict` is now that depth-cut too. It used to abort
    `--n2-classify` and `disjoint`.
  - **`consistent`'s bounded fall-through probe** (the wedge route, `RUSTDL_CONSISTENCY_FALLBACK_MS`):
    a `NoVerdict` there is now that probe's ordinary give-up (`incomplete`, exit 3), without
    #449's bug note. So `justify`, `repair` and `prove` on an inconsistent KB no longer read it
    as one either.
  - **`realize --properties`** no longer turns an error of its property step into a
    `# … unavailable` comment with exit 0; the error is the command's.
- **classify no longer reports a `TBox`-only inconsistent ontology as determined-consistent
  when its unsat probes were cut (#466).** classify's consistency probe is admitted on an
  empty unsat set only where that set may be incomplete, and that admission required an
  `ABox`. On a `TBox`-only KB whose per-class unsat probes were all cut (a slow build, a
  tight budget or the node cap), the probe never ran, and `classify --json` read
  `consistent: true, consistency_undetermined: false` with `unsatisfiable: []`. A cut unsat
  probe (`ClassificationStats::cut_unsat_probes`, new) now admits the probe on any run: it
  proves the inconsistency, finds a model, or reports `consistency_undetermined`. A cut
  subsumption pair alone does not admit a `TBox`-only run, since it hides no unsatisfiable
  class. This also fixes the flaky `classify_probe_giveup_cli` test.
- **`consistent` answers inputs classify's saturation fast path admits, with no individual, from
  the EL saturator, as classify does (#459).** Such an input reached no verdict-bearing route: the
  EL closure can only prove inconsistency, and without an individual there is no consistency
  wedge. It fell through to the unbounded main-tableau `decide(Top)`, which a `⊤ ⊑ ∃r.B` GCI with
  cyclic existential definitions kept busy for minutes (12 of the 1000 el_top cases past 30 s;
  case 74 past 300 s). classify answered the same inputs in under a second.
  - Now, when the IR names no individual (no ABox axiom, no TBox nominal) and
    `saturation_fast_path_admits` holds, `consistent` = `!(globally_inconsistent || top_is_unsat)`
    on the saturator's closure, with `answered_by_saturation` and `pure_el_mode` set. The bounded
    API saturates under its deadline, and a cut closure is no verdict (`None`), never `true`.
  - Reproducer `min-00074`: 0.05 CPU-s (was 6.9). el_top net (1000 cases, 30 s cap): no rustdl
    failures (main: the 12 cases), no findings, classify's guarantee rate unchanged.
  - ORE pool (1,920 files, `consistent`, 60 s cap, main vs branch): no verdict changes and no
    `incomplete` changes. The shortcut answers at least 567 files (all consistent), at a median
    0.81× main's CPU (`ore_ont_2658`: 25 → 2 s); elsewhere 1.01×. `ore_ont_13224` now answers in
    ~18 s (main: past 180 s).
  - `RUSTDL_CONSISTENT_EL_FASTPATH=0` restores the old route. With
    `RUSTDL_SAT_INCONSISTENCY_ALL_SURFACES=0` the shortcut is off too.
  - Tests: `consistent_el_fastpath.rs` has 15 inconsistent and 3 consistent gate-admitted
    canaries. Each runs through `consistent` (with its stats), classify, the bounded API and
    (inconsistent ones) the flag-off route, and has an empty `certified_unlowered`. Scope tests
    cover inputs with individuals (also with the wedge off) and inputs outside the gate (a
    union, a functional data role with clashing values). Unit tests pin that a cut saturation is
    no verdict, also through the bounded API, which must return soon after its deadline. Nine
    sabotages (including dropping K⊤ from `top_is_unsat`) each turn a named test red.
- **`subclass`, `explain` and `is_subclass_of` no longer hang in the hypertableau wedge
  (#457).** The named subsumption query tried its H4 wedge with no deadline before the main
  tableau. On an 8-axiom inconsistent `TBox` (shrunk from generated case 438) the wedge
  searched without end (killed at 300 s), while the main tableau answers in milliseconds;
  the query node cap never fired, since it bounds only the main tableau. The wedge now runs
  under `RUSTDL_QUERY_WEDGE_MS` (default 3000 ms, `0` = unbounded), and a stall falls
  through to the main tableau, as any non-proof already did. Only `Subsumed` from the wedge
  is used, so a cut never becomes an answer; a pair the wedge would prove only after the
  budget, and the main tableau cannot decide under its node cap, would become `unknown`
  (exit 3), and a 9,335-call sweep against main found none. The vacuous answer on that inconsistent `TBox` still
  carries no signal (#457's second residual, tracked apart).
- **A tableau `NoVerdict` is a give-up on the CLI, not a crash (#449).** `NoVerdict` is the
  tableau's internal limit: the deterministic saturation ran out of iterations (as in the #437
  livelock), or the search hit its depth cap with time left. Every command passed it up as exit 1
  with an error chain and no output, while its other give-ups print `unknown` and exit 3. Now
  every command that lets it reach `main` prints `unknown`, writes "the tableau reached an internal
  limit without a verdict (NoVerdict). This is likely a reasoner bug; please report the input." to
  stderr, and exits 3. `consistent --json` emits its object with `consistent: true,
  incomplete: true`, as for its other give-ups, and `explain` keeps its
  `{sub} ⊑ {sup} : unknown — …` line. The other `--json` commands print `unknown` without a JSON
  object on this path. The Rust API and Python still return the error. New knob
  `RUSTDL_TABLEAU_SATURATE_ITERS` (default 4096): the saturation's per-frame iteration cap, which
  the tests set to 1 to force the give-up. No known input reaches `NoVerdict` since #437.
- **`classify` no longer loses `family.ofn`'s inconsistency to its 12 s pre-check budget
  (#447).** The `ABox`-saturation pre-check took 5.4–12.6 s on the coder host, not the
  2585 ms the budget was sized on (another host, August), so the budget cut it: 1 of 12
  classify runs reported `consistent: true` with no unsatisfiable classes (2 of 10 cuts in
  #428's runs of the same saturation behind `sat`). The cost
  was Rule 4 (role chains, transitivity): its ~101 M candidates for 228 149 new edges were
  each a lookup in the global edge set. That loop is memory-latency-bound, and a flag-off
  codegen change at 9f74f15b had doubled its instructions. Now, when an outer edge has at
  least 8 candidates, Rule 4 first checks them in a small cache of the conclusions already
  known for that edge's fixed endpoint. A miss is still decided by the global edge set.
  The cache only ever holds known edges, and the rounds, rule order and fixpoint are
  unchanged.
  - family: pre-check 0.6–1.4 s (was 5.4–11.2 s), classify 1.4–2.9 CPU-s (was 6.4–11.0),
    same max RSS; 12 runs per arm, interleaved. `ore_ont_16315`'s unbounded pre-check: 42 s
    (the global check exceeds a 120 s cap; 295 s in an earlier unbounded run);
    `ore_ont_4609`: 0.7 s (was 5.1 s).
  - Over the 1,920-ontology ORE pool, local vs global check (same binary): the fixpoint is
    identical on all 1,891 inputs where both finish, and max RSS grows by at most 2.8 MB.
    Chain-sparse inputs, where the cache is not used, are unchanged within noise. The cache
    holds at most two ids per derived edge, so on a fixpoint of millions of edges (only the
    unbounded callers, `consistent` and `realize`, get that far) it costs memory in proportion.
  - `RUSTDL_ABOX_CHAIN_GLOBAL_DEDUPE=1` restores the global check, for A/B. New diagnostic
    counters `chain_join_attempts` and `chain_edge_set_probes` on `SaturationResult`.
  - Tests: a differential proptest (global vs local at the shipped threshold and at 1, over
    random 2-/3-hop chains of every polarity), per-polarity and both-direction canaries, a
    host-independent guard on the global lookups, and the release-only family budget test
    now requires 3× headroom instead of "above the cost".
  - No budget or default changed.
- **`classify` reports when its consistency probe gives up (#446).** The probe that
  `classify` runs when it found an unsatisfiable class (or on an incomplete `ABox` run, or
  with counted data values) ends with a bounded `⊤` check (200 ms,
  `RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS`). When that check was cut, or hit the search's
  depth limit, it recorded nothing, so `classify --json` said `consistent: true` with
  `consistency_undetermined: false`. #437's reproducer B read that way under a zero budget.
  It now sets `consistency_undetermined: true`, and the new
  `ClassificationStats::consistency_probe_gave_up` records the probe's last outcome; a later
  verdict replaces an earlier give-up. `incomplete` is unchanged: it still means only that a
  pair deadline fired. `completeness_guaranteed` cannot change, because the probe never runs
  on the pure-EL path. Over the 1,920 ORE ontologies (two arms, 60 s cap) the answers
  (consistency, unsatisfiable classes, equivalences, subsumptions) are identical on all 1,761
  that both arms finished. `consistency_undetermined` flips on 8 of them in the sweep, of which 4 reproduce serially on an idle core: `ore_ont_6132` and `9899` give up
  even at 30 s, `6934` hits the depth limit, and `4903` decides at 30 s, so 200 ms is tight
  there.
- **The EL saturator lowers `⊤ ⊑ D` in full, and gives `⊤ ⊑ C` to every class (#444,
  #445).** Both were pure-EL misses reported under `completeness_guaranteed: true` (Konclude
  and HermiT agree on every reproducer).
  - #445: the `⊤`-LHS arm kept only `D`'s atomic conjuncts, so `⊤ ⊑ ∃r.B`, `∃r.B ⊑ X` missed
    `X ≡ ⊤`. A non-atomic `D` now lowers as `K⊤ ⊑ D` through the ordinary atomic-LHS
    lowering, for one shared ⊤ key `K⊤` that every class is below. `⊤ ⊑ ∃r.B`, `B ⊑ ⊥` is
    now reported inconsistent by `classify` (it said `consistent: true`).
  - #444: `⊤ ⊑ C` reached the user classes only, so a synthetic fact target (a marker for
    `∃s.B`, a Tseitin conjunction) never got `C`, and `⊤ ⊑ T`, `X ⊑ ∃r.∃s.B`, `∃r.T ⊑ W`
    missed `X ⊑ W`. The broadcast now covers every class id.
  - `prove` gives a complete step proof where the derivation goes through `K⊤` or through a
    synthetic's `⊑ C`: `X ⊑ K⊤` is a definition, and a synthetic's `⊑ C` cites the `⊤ ⊑ C`
    axiom. A named class's `⊑ C` from a told `⊤ ⊑ C` is still unrecorded, so `prove` falls
    back to a justification there, as before.
  - Layer 2's `top-lhs-nonatomic` site, which recorded the #445 drop, is retired (12 sites
    remain). A new `el_top` generator profile plants ⊤-LHS GCIs, which `el_guaranteed`
    never emits.
- **`sat`, `subclass` and `explain` run the inconsistency guard (#428).** They went straight to
  the `ABox`-seeded tableau: on `family.ofn` (inconsistent) `sat :Aunt` ran past 60 s with no
  answer, and on other inconsistent KBs they returned the vacuous "unsat" / "yes". Now they run
  #313's guard first (`ABox` saturation, the EL saturator's `⊤ ⊑ ⊥`, `abox_check`, the reflexive
  empty clause) and error `Inconsistent` (exit 1). After a positive answer that is not a
  tautology they run the #369 lazy check, as `sat-expr` / `subclass-expr` do; an undetermined
  consistency keeps the answer and sets the new `QueryStats::consistency_undetermined` (CLI
  stderr warning, Python `ConsistencyUndeterminedWarning`). `sat owl:Thing` and
  `owl:Thing ⊑ owl:Nothing` are the consistency check itself (#427) and run neither.
  `RUSTDL_CLASS_QUERY_GUARD=0` reverts this for the named queries only; the expression queries'
  new bounds below revert with `RUSTDL_QUERY_GUARD_ABOX_MS=0` and
  `RUSTDL_QUERY_LAZY_LIGHT_MAX_AXIOMS=0`. family: `sat`/`subclass`/`explain` error in ~7–12 s
  instead of no answer. `prove` on family still does not finish (600 s, as on main): its
  justification search decides the entailment on each subset.
  - **The guard is cheaper and bounded, for `sat-expr` / `subclass-expr` too.** Its EL closure is
    handed to the query, which no longer saturates twice. Its `ABox` saturation, unbounded on
    main, is bounded at 3 s in classify's high-work class and unbounded in the low-work class
    (`RUSTDL_QUERY_GUARD_ABOX_MS` overrides, `0` = unbounded). Unbounded, it never finished on
    `ore_ont_{10838,15846,16315,3087,1199,7557}`, which the query alone answers in under 10 s.
    A cut saturation is no verdict.
  - **The light lazy check builds no wedge above 5 M lowered axioms**
    (`RUSTDL_QUERY_LAZY_LIGHT_MAX_AXIOMS`, `0` = no limit); the verdict is then undetermined.
    The build takes ~0.5 GB per million axioms: on `ore_ont_1833` / `ore_ont_5368` (14–18 M) it
    took ~7 GB and `subclass-expr` aborted under an 8 GB limit on main.
  - Residual: an inconsistent KB in the high-work class whose `ABox` clash takes longer than 3 s
    to derive still reaches the tableau and can stall, as `sat-expr` already could.
  - Measured against main over the 1,146 `ABox`-bearing ORE ontologies (20 s cap): 0 answer
    changes; every new error has an inconsistency witness; CPU `sat` +2.1%, `subclass` +27% (the
    lazy check it never ran before), `sat-expr` −3.9%, `subclass-expr` −10.1%.
  - **`prove`** runs the guard before its step proof and the lazy check after one. On an
    inconsistent KB it reports the entailment as holding, with a minimal entailing set (typically
    the inconsistency core) and the new `ProveFlags::kb_inconsistent` / `prove --json`
    `kb_inconsistent`; the text mode points at `justify <file> inconsistent`.
  - `justify`'s subclass, equivalence, disjointness and unsatisfiability checks map the guard's
    `Inconsistent` to "entailed", as its instance check already did.
- **`consistent` and `sat` no longer fail with `NoVerdict` on `ObjectHasSelf` over an inverse
  role (#437).** The main tableau stores a self-loop as a forward `r(x, x)` but read it only as
  `r`, so `Self(r⁻)` never saw the loop it had added and added another on every sweep, until
  saturation ran out of iterations. A 5-axiom `TBox` exited 1 with "tableau bailed out without a
  verdict" on `consistent` and on `sat` for every class. The loop is now read in both
  polarities (it is `r(x, x)` and `r⁻(x, x)` at once). The same fix finds the clash between
  `Self(r)` and `¬Self(r⁻)` (or `¬Self(s)` with `s ≡ r⁻`, or `¬Self(s⁻)` with `r ⊑ s`), where
  `sat` used to answer `sat` for an unsatisfiable class. Both #437 reproducers now match
  Konclude and HermiT: A is consistent, and B is inconsistent. `classify` now reports B
  inconsistent too: its consistency probe's bounded `⊤` check hit the same livelock and ran
  out its budget, so it reported `consistent: true`. The wedge already read a loop in both
  polarities, so `classify`'s class answers were right on every shape.
- **The EL saturator handles a `⊤` filler in every position the pure-EL gate admits (#435,
  #436).** These were missed entailments under `completeness_guaranteed: true`, found by the
  #363 generated net (`el_guaranteed`, 101 findings in 1000 cases; Konclude and HermiT agree).
  - #435: the ⊤-witness for `X ⊑ ∃r.⊤` had no subsumers, so `Range(r, F)` never reached it and
    `∃r.F ⊑ W` could not fire. It now stands for the set of `r`-successors and carries every
    range of `r` and its super-roles, plus every `⊤ ⊑ C`. The `domain(r)` inference is
    unchanged.
  - #436: a nested `∃s.⊤` lowered to nothing.
    - As a trigger (`∃r.∃s.⊤ ⊑ W`), it dropped the axiom. It now fires on any `s`-successor.
    - As a domain-GCI head (`∃r.⊤ ⊑ C ⊓ ∃r.⊤`), it dropped the whole head, `C` included.
    - As a fact, it lost the inner edge. It now keeps it, with `Range(s)` and the #84 chain
      ranges.
    - An `∃r.⊤` operand of a conjunction on the left side, and the consequent of
      `∃r.B ⊑ ∃s.⊤`, used to drop their axiom. Both are lowered now.
    - The consequent of `∃r.B ⊑ ∃s.D` also gains the `Range(s)` fold.
  - On the generated net's 1000 cases, 1000 are now clean against 899 before, with the
    guarantee unchanged (998).
  - `prove` renders the two new synthetic classes, `∃r⁻.⊤` and `∃r.⊤`.
  - `verify-el`: `topwitness.ofn`'s `LabelNotClosed` residue rested on this defect and is
    gone. The fixture gains a consumer row (`A ⊑ W`).
- **The named-class queries answer `owl:Thing` / `owl:Nothing` as the built-in ⊤ / ⊥
  (#427).** `sat`, `subclass` (also `--saturation-only`), `instance`, `instances`, `explain`,
  `justify` and `prove`, plus the matching Rust and Python functions, used to refuse both
  IRIs (`class IRI not in ontology`, exit 1). With a `Declaration(Class(owl:Thing))` they
  answered **wrongly**, because the declaration interned an axiom-free ordinary class under the
  built-in's IRI. So `sat owl:Nothing` said `sat`, `subclass A owl:Thing` said `no`, and
  `instances owl:Thing` was empty. Every wrong answer was a missed entailment; none was a false
  positive.
  - A declaration of either built-in now interns nothing, so a declared file behaves exactly
    like the undeclared one. `Classification::classes()` no longer lists the two IRIs, and
    `classify`'s `# classes` count matches, and `convert_back` no longer emits the
    declaration. `DisjointUnion(owl:Thing …)` still interns one; it is a follow-up.
  - `C ⊑ owl:Thing` and `owl:Nothing ⊑ C` are true in every ontology. `C ⊑ owl:Nothing` is the
    unsatisfiability of `C`. `sat owl:Thing` and `owl:Thing ⊑ owl:Nothing` are the consistency
    check, with its flags and notes. `owl:Thing ⊑ C` is decided through a fresh class
    equivalent to ⊤. A typo beside a built-in is still refused (#409).
  - `instance` / `instances` of either built-in still error on an inconsistent ontology
    (#313, #419). `a : owl:Thing` holds anyway, but that error is how callers learn the
    ontology is broken.
  - `Classification::is_subclass` (Rust and Python) answers the built-in forms that the
    taxonomy determines. `owl:Thing ⊑ C` reads `false` there unless the ontology is
    inconsistent, as any fact it does not hold does; ask `is_subclass_of`.
  - `prove C owl:Nothing` gives a step proof when the EL closure derives it, and a
    justification otherwise. A tautology prints `holds in every ontology: no axioms needed`,
    and `prove --json` gains `justification_minimal`. An empty justification is reported as
    minimal on every fragment.
  - The Protégé plugin's `hasProof` now claims `C ⊑ owl:Nothing` and `owl:Thing ⊑ C`. It
    still declines the tautologies, which have no proof to show.
- **The materialize functions over `realize` and `classify` report their answer may be short
  (#391).** `materialize_existential_successors` and Python's
  `materialize_inferred_class_assertions` called `realize` and returned bare lists, so a cut
  instance probe or the pseudo-model prune could shorten them with nothing said; Python's
  `materialize_inferred_subclass_axioms` likewise dropped `classify`'s signals. Rust:
  `materialize_existential_successors_reporting` returns `incomplete` and
  `witness_prune_active` beside the rows (`direct_types_unverified` does not apply: the rows
  use entailed types). Python: the existential and class-assertion functions warn
  `IncompleteQueryWarning`, the class assertions also `DirectTypesUnverifiedWarning`, and the
  subclass pairs the same `IncompleteClassificationWarning`s as `classify`. Return types are
  unchanged. The class-assertion docs now say they return most-specific types only, which they
  always did. Neither function has a CLI surface.
- **`prove` refuses a class IRI that is not in the ontology (#409).** It answered "NOT
  entailed" (`prove --json`: `entailed: false`, `status: "not-entailed"`), a wrong definite
  answer: `prove Aa Aa` for a typo'd `Aa` said a tautology does not hold, and so did
  `A ⊑ owl:Thing`. It now errors as `subclass`, `sat` and the other named-class queries do
  (`class IRI not in ontology`, exit 1; `prove_entailment*` return
  `ReasonError::UnknownClass`, a change to the library API). `owl:Thing` / `owl:Nothing` are
  not in the named-class vocabulary unless the ontology declares them, so they are refused
  too (a declared `owl:Thing` still resolves to an ordinary class, as for `subclass`). The Protégé plugin no longer
  offers a rustdl proof for them (`hasProof` is false), so Protégé uses the explanation
  generator, which handles `X ⊑ owl:Nothing`.
- **`ABox` class assertions reach the tableau in NNF (#403).** The main tableau's `ABox` seed
  took each `ClassAssertion` class as written. A class assertion of a negated compound, such as
  `ObjectComplementOf(ObjectSomeValuesFrom(:r :B))` or the lowered form of a
  `NegativeDataPropertyAssertion`, was then an opaque label: no `∀`-rule fired and no clash was
  found. Checked against HermiT, the main tableau answered "consistent" for inconsistent `ABox`es
  (when it, not the consistency wedge, decided), and `instance` / `realize` missed entailments
  with default settings. Debug builds panicked on the tableau's NNF assertion instead. The seed
  now takes the NNF of each class. Output on `ABox`es that were already NNF is unchanged; on the
  ORE pool sample, 9 of 1,920 ontologies have such an assertion and none of their answers change.
- **`realize` checks undecided pairs of most-specific types (#388).** Off the saturation fast
  path, each pair of an individual's most-specific types that the hierarchy decided in neither
  direction is now decided with the main tableau under the per-pair budget, and a type proven
  to be a strict superclass of another listed type is dropped. A cut check keeps both and sets
  `direct_types_unverified`. `RUSTDL_REALIZE_VERIFY_DIRECT`, default ON (`=0` only reports).
- **Lever A sees nominals in property domains and ranges (#400).** `ontology_uses_nominals`
  decides whether classify's main-tableau probes may skip the `ABox` seed
  (`RUSTDL_CLASSIFY_TBOX_ONLY`). It ignored `ObjectPropertyDomain`/`ObjectPropertyRange`, so
  with `ObjectPropertyRange(:r ObjectOneOf(:a))` the `ABox` was dropped and an entailment that
  needs it was silently missed (`incomplete: false`). Latent at default settings, where the
  wedge answers first; reachable when the main tableau decides a pair (e.g.
  `RUSTDL_HYPERTABLEAU=0`). Both matches in the predicate are now exhaustive. No ORE ontology
  is affected.
- **`prove` no longer reads a reasoner give-up as "NOT entailed" (#402).**
  - **Top-level give-up:** when the subsumption check hit the node cap, `prove` printed `NOT
    entailed: … does not hold` and exited 0, and `prove --json` gave `entailed: false`. It now
    prints `unknown` and exits 3. `prove --json` keeps `entailed: false` (its sound direction, as
    `consistent --json` does) and adds `status: "unknown"` and `incomplete: true`.
  - **Justification fallback:** a give-up there sets `incomplete` and warns. A fallback that found
    no justification after the entailment was shown is reported as entailed, never as "NOT
    entailed" as before.
  - **Node cap:** `prove` now holds the single-query node cap (`RUSTDL_QUERY_MAX_NODES`, default
    500000) like `subclass` / `explain`, so the two cannot disagree on one query. That covers the
    justification fallback too: its QuickXplain probes run at 500k, not `justify`'s 50k, which
    only adds answers but can take longer.
  - **Rust API:** `ProveEntailmentResult::Unknown` (a new variant) and
    `prove_entailment_rcstr_reporting`.
  - **Protégé plugin:** a fallback with no justification is refused instead of being shown as a
    proof with no premises, and `ProveJson` parses `status` / `incomplete`.
- **`sat`, `subclass`, `explain`, `sat-expr` and `subclass-expr` no longer hang on an
  `ABox`-bearing ontology without nominals (#401).** They seeded the whole `ABox` into a
  deadline-free main tableau. On `pizza.ofn` (31 individuals, no nominals) each query ran past
  120 CPU-s while `classify` and `consistent` took 0.1 s. When neither the ontology nor the
  query has a nominal, they now first run the old seeded probe under a 3 s budget
  (`RUSTDL_QUERY_SEEDED_FIRST_MS`, `0` = skip it), so queries it answers keep their cost and
  answer. If it does not finish, they settle consistency (bounded: the saturator and
  `abox_check` verdicts, then the `ABox`-seeded wedge under the 10 s fallback budget). On a
  consistent KB the probe runs without the `ABox`, which is exact (disjoint-union closure of
  nominal-free SROIQ(D)); on an inconsistent one the answer is "unsatisfiable" / "subsumed";
  if consistency is undetermined, the seeded probe runs as before. `RUSTDL_QUERY_TBOX_ONLY`,
  default ON, `=0` reverts.
  - New signal, separate from `incomplete`: when consistency rests on a trusted wedge `Sat`,
    `QueryStats::relies_on_trusted_consistency` is set, `sat-expr`/`subclass-expr --json`
    report `relies_on_trusted_consistency`, the CLI prints a stderr note, and Python emits
    `TrustedConsistencyWarning`. `prove` reports it too, on a "NOT entailed": the stderr note,
    and `relies_on_trusted_consistency` in `prove --json` (Rust: `ProveFlags`, returned by
    `prove_entailment_rcstr_reporting`).
  - Cost: a query the seeded probe does not answer in 3 s pays those 3 s before the skip
    (pizza `sat :Pizza` 3.0 s). One whose consistency stays undetermined pays the seeded
    attempt and the wedge budget before the old seeded path runs.
  - New API for callers that probe subsets of one ontology (`justify`, `repair`):
    `query_consistency_verdict` settles the parent once and `assume_query_consistency`
    lets the subset probes inherit it.
- **The structural property surfaces derive what their own axioms entail (#389, #390).** Each
  fix has its own flag, default ON (`=0` reverts):
  - `SymmetricObjectProperty(p)` makes `p ≡ p⁻`, so with `InverseObjectProperties(p q)` it
    gives `p ≡ q` (`RUSTDL_PROPERTY_SYMMETRIC`);
  - told property disjointness reaches sub-properties and inverses, and `ObjectInverseOf`
    members are no longer skipped (`RUSTDL_PROPERTY_DISJOINT_DOWN`);
  - `AsymmetricObjectProperty(p)` makes `p` disjoint from `p⁻`
    (`RUSTDL_PROPERTY_ASYMMETRIC_DISJOINT`);
  - `owl:topObjectProperty` / `owl:bottomObjectProperty` (and the data pair) are seeded, so
    `top ⊑ p` puts every property below `p` and `p ⊑ bottom` puts `p` below every property
    (`RUSTDL_PROPERTY_TOP_BOTTOM`);
  - a one-leg `ObjectPropertyChain([p]) ⊑ s` is `p ⊑ s` (`RUSTDL_PROPERTY_UNIT_CHAIN`);
  - an anonymous individual takes part in the `SameIndividual` folding of data values
    (`RUSTDL_DATA_VALUES_ANONYMOUS`).

  HermiT agrees on every case it can decide.
- **`justify`, `repair`, `diagnose` and `report` no longer read a reasoner give-up as "not entailed"
  (#396).** Each entailment probe under them (node cap `RUSTDL_MAX_NODES`, a cut instance probe, the
  consistency fallback deadline) folded a give-up into "not entailed" with no signal. At justify's
  50k cap, 78 of 2,943 sampled ORE `subclass` queries (2.7%, in 16 of 589 ontologies) give up at
  the top level, and `justify` printed each as "not entailed (no justification)". Now:
  - a top-level give-up prints `unknown` and exits 3 (`justify --json`: `status: "unknown"`);
  - a give-up inside the search keeps the sound result, sets the new `justify --json` field
    `incomplete` (give-up meaning), clears `minimal` for a justification whose QuickXplain gave up,
    makes `enumeration_complete` false under `--all`, and warns on stderr;
  - `diagnose` warns when a class's unsatisfiability check hit the cap (it used to print
    "coherent" for an unsatisfiable class) and marks an unwitnessed `consistent`; `report` shows a
    banner;
  - Python's `justify`, `justify_all`, `repair`, `diagnose`, `debug` and `PreparedOntology.justify*`
    emit `IncompleteQueryWarning`, with return types unchanged;
  - Rust: `justify::Verdict`, `entails_reporting`, `JustifyOutcome` and `*_reporting` twins of the
    justification finders; `Repairs::{incomplete, unverified_gave_up}`; `Diagnosis::incomplete`.
- **`repair` no longer reports a repair whose verification gave up (#396).** A capped
  verification probe answered "not entailed", so the candidate was accepted as verified: a claim
  that removing those axioms breaks the entailment, made without showing it. Such candidates are
  now dropped and counted in `Repairs::unverified_gave_up`.
- **`justify subdata-property` / `disjoint-data-property` no longer report an entailment after
  their consistency guard gives up (#396).** The guard read its own give-up as "consistent", so
  the main probe's clash (possibly the guard's own) reported a non-entailed axiom as entailed
  (HermiT confirms the counter-example). The result is now `unknown`.
- **`classify` no longer ignores nominal identity (#383), `RUSTDL_CLASSIFY_WEDGE_NOMINALS`,
  default ON (`=0` reverts).** The classify wedge was built without nominals, so two nodes that both
  carry `{a}` never merged. `classify` trusts that wedge's `Sat` in its unsat probe and in the
  label heuristic, so it missed every entailment that needs two occurrences of `{a}` to be one
  individual, with `incomplete: false`, while `sat` and `subclass` were right. Examples, each
  confirmed by HermiT:
  - `X ⊑ ∃r.({a} ⊓ C) ⊓ ∃t.({a} ⊓ D)` with `C ⊓ D ⊑ ⊥`: `X` is unsatisfiable;
  - `X ⊑ ∃r.({a} ⊓ C) ⊓ ∃t.{a}` with `∃t.C ⊑ Y`: `X ⊑ Y`. The label heuristic pruned this
    pair before any tableau call;
  - `Q ⊑ ≥2 r.A`, `A ⊑ ∃s⁻.{a}`, `s` functional (the `TBox` form of #362): `Q` is
    unsatisfiable. This one also needs #376's guard.

  The engines are now built `with_nominals`, as the consistency engine already was. That
  happens only when a classify clause mentions a nominal class, so individuals that occur
  only in the `ABox` cost nothing.

  Three changes to the shared wedge code, which `consistent` also runs, keep this affordable:
  the scan for nominal-mentioning clauses is computed once per clause index and shared;
  `is_blocked` skips #376's nominal-neighbour walk when no node carrying a nominal has a `≤`;
  and that check is cached on the engine (saved and restored with each branch). It was
  computed per `is_blocked` call, which made blocking quadratic in the node count: the first
  cut lost `ore_ont_6833`'s `consistent` verdict. Answers are unchanged. On ORE, CPU time is
  flat except `ore_ont_9540` (`classify`, 22 → 41 CPU-s, same answer): with nominals its
  per-class label probes run out of budget, so the label heuristic prunes fewer pairs.
- **A query whose probe gives up no longer looks like a definite answer (#363 A2).** No answer
  changes; only the signal is new. Changes:
  - `sat`, `subclass` and `explain` folded a live-node-cap trip (`RUSTDL_MAX_NODES`) into "sat" /
    "no", exit 0, and `is_class_satisfiable_with_stats` / `is_subclass_of_with_stats` reported
    `incomplete: false`. They now print `unknown` and exit 3, and set `incomplete`.
  - `instance` prints `unknown` and exits 3 on a cut probe; `instances` and `realize` warn on
    stderr. The Rust side already computed the flag; the CLI and Python called the bare forms.
  - `realize` with `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` now counts a node-cap trip as a cut probe.
  - Python `is_consistent`, `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`,
    `instances_of` and `realize` emit `IncompleteQueryWarning` on a give-up. Return types are
    unchanged.
  - `consistent`: when the #344 data-counting verification of a wedge `Sat` gives up, it now
    prints `unknown` and exits 3, with `incomplete: true` in `--json`, instead of
    `consistent`/exit 0. `is_consistent_with_timeout` returns `None` there. This matches the
    existing #182 give-up; the Protégé plugin reports a non-zero exit as an error.
  - Measured on a seeded ORE sample (pinned release builds, 60 s cap): `consistent` changed on 1
    of 96 measurable ontologies (`ore_ont_14379`, deterministically), with no verdict changed;
    `realize` reported a cut probe on 1 of 58 completed.

- **The wedge no longer blocks against a node that a nominal's `≤` counts (#376),
  `RUSTDL_WEDGE_NN_GUARD`, default ON (`=0` reverts).** `consistent` called `Q ⊑ ≥2 r.A`,
  `A ⊑ ∃s⁻.{a}`, `s` functional, `Q(d)` consistent, and also #361's `p0289` reduction
  (`{a} ⊑ ≥3 r.A`). The wedge blocked the second witness by the first, which carries no nominal
  but sits next to `a`. A copy of it would give `a` a second `s`-neighbour, so the clash with
  `≤1 s` never formed. This is the wedge's half of #362. Changes:
  - a candidate blocker that a non-over-full `≤k r.q` at a nominal neighbour counts is refused.
    The check runs only on a block that would otherwise fire. An edge by which the neighbour
    generated the candidate is not counted, since a copy does not duplicate it;
  - the check cascades through a node the guard itself refuses, up to depth 4, so a nominal two
    edges away is seen;
  - a node whose `∃`/`≥` was skipped because it was blocked is re-fired at the leaf until the
    graph stops changing. Nothing re-fired those skips once the node was unblocked.

  Known misses, each pinned by a test to FLIP:
  - the two-edge shape with `InverseFunctional(t)` instead of an explicit `≤1 t⁻`, because
    conversion declines to emit that bound for it;
  - `classify` on the TBox form (`Q ⊑ ≥2 r.A` and the rest, without `Q(d)`). Fixed by
    `RUSTDL_CLASSIFY_WEDGE_NOMINALS` (#383), above;
  - with `RUSTDL_RESEED_VERIFY=0` the fix is lost: the #137 re-seed net is what re-checks a
    block made before its blocker became counted, and re-fires the skips.

  Sweeps over ORE against main, with every flagged row rechecked serially by CPU time at 5 runs
  per arm: classify, `consistent` and realize give no answer differences, and every flip is at
  the 60 s cap. The missed-entailment net reads +9 under load, but the rows behind it give
  identical answers serially and at `--pair-timeout-ms 1000`; FP 0.
- **`sat` no longer misses `Q ⊑ ⊥` when the witnesses that should clash meet at a nominal (#362),
  `RUSTDL_NOMINAL_BLOCK_GUARD`, default ON (`=0` reverts), main tableau.** With
  `Q ⊑ ≥2 r.A`, `A ⊑ ∃s⁻.{a}` and `s` functional, `sat Q` said satisfiable. Anywhere blocking
  blocked the second `r`-witness by the first, so `a` saw one `s`-neighbour instead of two. A
  blocked copy of a node next to a nominal would add a neighbour to it, and that can break the
  nominal's `≤n`. Changes, as in SHOIQ:
  - a node that carries a nominal, or that a `≤` at a nominal neighbour counts while that `≤` is
    not over-full, is neither blocked nor a blocker;
  - an `∃` into a nominal fires first and folds into the nominal's existing node;
  - further generation at a counted node waits while its `≤` is over-full;
  - a `≤` merge prunes the merged node's blockable subtree instead of reparenting it. Without
    the prune each merge left a child nothing could block. That loop also made the `≤1` sibling
    of #373 run forever; it now terminates.

  This is a guard plus prune, not the NN-rule. Known misses, each pinned by a test to FLIP:
  - a nominal two edges below the blocker;
  - the wedge's half (#376): a wedge blocker merely next to an individual. Fixed by
    `RUSTDL_WEDGE_NN_GUARD`, below.

  Sweeps over ORE against main, with flagged rows rechecked serially at 5 runs per arm:
  - classify, `consistent` and realize: no lost answers; the classify DIFFERs reproduce
    identically and the flips are at the 60 s cap;
  - realize gains 36 types on `ore_ont_7342`, all confirmed by HermiT;
  - classify recovers 3 ontologies;
  - the missed-entailment net gains 6, with FP 0.
- **The wedge no longer blocks against a node that carries a visible nominal (#361),
  `RUSTDL_WEDGE_NOMINAL_BLOCK_GUARD`, default ON (`=0` reverts).** `consistent` called
  `{a} : ≥3 s.{a,b}` consistent, and also the inverse form `{a} ⊑ ≥3 s⁻.{a,b}`. The wedge made
  three `≥3` witnesses and blocked two of them by the first. The first then picked `{a}` and
  merged into `a`, but stayed their blocker, so the disjunction never ran on the other two and
  the pigeonhole clash never formed. A blocked copy of a node carrying `{a}` is a second element
  with `a`'s class. The main tableau's anywhere blocking already refused such blockers; the
  wedge had no such exclusion.

  The refusal covers only the nominals a copy could contradict:
  - a nominal that some clause head forces (a TBox nominal);
  - every nominal, when some `≤` counts predecessors (an inverse `≤`, an inverse-stored edge
    on a counted role, or a symmetric or polarity-crossing hierarchy).

  In the `ABox`-seeded engine every individual is a nominal. Refusing all of them, and doing
  the check on every blocking call, cost large `ABox`es their `consistent` verdicts by pushing
  them past the time budget. So the check runs only on a candidate that would otherwise block.
  Classify is not affected, because its wedge has no nominal classes.

  Sweeps over ORE, main against the fix, with flagged rows rechecked serially at 5 runs per arm:
  - `consistent` (1,159) and realize (200): no answer changes;
  - `ore_ont_16853` occasionally decides where main never does (1/5 against 0/5).
- **Soundness: a self-loop made by a search decision no longer back-jumps past that decision
  (#373).** `Irreflexive(r)` is enforced in the main tableau as `¬∃r.Self` on every node. The clash
  on a self-edge took only that label's deps, which are always empty. When a search decision made
  the self-loop, the clash did not depend on the decision, so the search skipped its remaining
  options and called a satisfiable class unsatisfiable. Two ways to make such a decision:
  - a `≤n` merge choice;
  - a disjunct `∃q.Self` with `q ⊑ r`.

  So `A ⊑ ∃r.A ⊓ ∃s⁻.{a}`, `{a} ⊑ ≤2 s`, `Irreflexive(r)` gave `sat A` = unsat, and `subclass A`
  = yes for any class. The model `{a, y0, y1}`, `r = {(y0,y1),(y1,y0)}` shows it is satisfiable.
  The `⊥` now carries the self-edge's deps. The `≤n` trial merge, used when the merge choice point
  is off, now also rejects a merge whose survivor has such a self-loop at once. That covers a
  fused edge and one made from a merged `∃q.Self`. A loop that appears only after further rules
  fire is still committed to, as with the trial merge's other deeper clashes. No flag, since this is a soundness
  fix. `classify` was not affected on the reproducer (the wedge answers it).

  Sweeps over ORE, main against the fix, with every flagged row rechecked serially by CPU time:
  - classify (1,920), `consistent` (1,159) and realize (200): no answer changes;
  - missed-entailment net: FP 0, ΔMISSED 0.

  Still open: the same shape with `≤1 s` and no `Irreflexive` does not terminate (#362).
- **Classify uses individual equalities the KB forces (#354), `RUSTDL_CLASSIFY_DERIVED_SAME`,
  default ON (`=0` reverts).** In the classify wedge a nominal `{a}` is an ordinary class, and an
  equality between individuals reached it only when asserted. So `x : W`, `W ⊑ ≤1 f`, `f(x,a)`,
  `f(x,b)`, which forces `a = b`, left `∃p.{a}` and `∃p.{b}` apart, with `incomplete: false`. The
  corpus instance is `ore_ont_7668` (wine), which missed `SauvignonBlanc ≡ Semillon`; there the
  grapes' equality follows only by contradiction. Classify now tests candidate pairs on the
  ABox-seeded wedge: individuals that share a subject or object through a role some counting
  construct bounds, at least one of them a nominal in the TBox. `KB ∪ {a ≠ b}` inconsistent means
  `a = b`, which is then added as `SameIndividual`. Probes are capped
  (`RUSTDL_CLASSIFY_DERIVED_SAME_MAX`, 64) and budgeted (`RUSTDL_CLASSIFY_DERIVED_SAME_MS`, 1000,
  clipped to the global deadline), and probing stops after 8 consecutive undecided probes
  (`RUSTDL_CLASSIFY_DERIVED_SAME_STALLS`). Candidates left undecided are reported as
  `derived_same_undecided` in `classify --json`, Python and the Protégé plugin, separately from
  `incomplete`. On `ore_ont_7668`: 1 candidate, 1 equality, 12 ms, MISSED 2 → 0 against Konclude.
- **Queries seed the individuals named only in TBox nominals (#356), `RUSTDL_QUERY_TBOX_INDIVIDUALS`,
  default ON (`=0` reverts).** A named individual exists in every model. `consistent` already seeded
  these, but the probe behind `sat`, `subclass`, the disjointness and same-individual probes and
  realize did not. So on a KB inconsistent only through such an individual (`{b} ⊑ ≥2 r`, `r`
  functional), `consistent` said inconsistent while `sat Q` said `sat`. Seeding restricts the probe
  to genuine models, so it adds only real clashes. `same_individuals` also stopped dropping the
  `a ≠ b` fact for two TBox-only individuals, which made `{a} ⊑ {b}` read "not same". On a KB
  inconsistent in a way only the tableau finds, the instance and same-individual queries now answer
  vacuously (every membership holds) instead of returning the weaker KB's answers; neither version
  errors, because the cheap inconsistency guard (#313) is unchanged by design. `disjoint_classes` now
  errors when the classify run it already makes proves the KB inconsistent; it used to report "no
  disjoint pairs". Classify is unchanged.
- **The #355 MRV rank no longer walks away from the clash, and its key is cheaper (#371),
  `RUSTDL_MRV_GEN_LOCAL`, default ON (`=0` reverts the order change).** #355 ranks open
  disjunctions by viable disjuncts first. On `ore_ont_7610` that promoted `C ∨ ∃r.D`
  disjunctions whose `C` was already refuted, on ~240 nodes in a row. Each only forces a
  successor, so the search never got back to node 0, where the clash is: `consistent` ended
  `Stalled` at the depth cap and fell back to the main tableau. Now a disjunction whose only viable
  disjuncts generate (`∃`, `≥n`) keeps the viable-first rank only against a best candidate at its
  own node. The #355 wins keep a viable class disjunct and are unchanged. Separately, computing the
  key cost about half of `ore_ont_10517`'s classify: every live class disjunct probed every node
  label in a hashed set. The scan now stops on a candidate that cannot beat the best key (the pick
  is unchanged), and the refutation walks the class's disjoint partners, built on first use.
  Instructions, single-threaded, main → this change:
  - `ore_ont_7610` `consistent` 5.4 → 0.61 G (wedge `Unsat` again), classify 4.2–4.7 → 0.52 G;
  - `ore_ont_10517` classify 41.2 → 16.9 G (17.5 G with #355 off);
  - `ore_ont_10019`, `6485`, `1707` `subclass SulfoxideGroup SulfinicAcidGeneralGroup` unchanged;
  - `ore_ont_13928` `consistent` was not slower: 18.96 G both before and after #355.

  Sweeps over ORE (classify 1,920, `consistent` 1,159), main against this change and against
  `RUSTDL_MRV_GEN_LOCAL=0`, every flagged row rechecked serially in all three arms:
  - no answer changes (`ore_ont_12698` differs run to run in every arm, at the 5 ms budget);
  - no ok → DNF (`ore_ont_16008` and `11005` sit at the 60 s cap in every arm);
  - `incomplete` on the 48 flagged rows: 29 runs (main), 33 (flag off), 27 (this change);
  - MISSED net (400 ontologies): FP 0 in both arms, and no MISSED change.
  `ore_ont_7775` cuts its 273-pair class at the per-pair budget in roughly a third of runs, in
  every arm. Peak RSS: within 1% (`ore_ont_10425` 5,375 → 5,427 MB).
- **The wedge tries a disjunction it can refute first (#355), `RUSTDL_MRV_REFUTED`, default ON
  (`=0` reverts).** `subclass SulfoxideGroup SulfinicAcidGeneralGroup` on `ore_ont_10019` / `6485`
  ran past 300 s (HermiT: 2.7 s). MRV ordering ranked open disjunctions by live disjuncts only, so a
  disjunction whose every disjunct already clashed tied with the generating
  `CarbonGroup → Aryl ∨ Alkyl` and lost the first-found tie-break. The search then failed every
  branch at depth ~100, too slowly for the divergence cut. The rank is now `(viable, live)`. A
  disjunct is not viable when its class is excluded or told-disjoint from a label, when it is
  `≥n r.q` under `≤m r.q` with `m < n`, or when it is `≤0 r.q` at a node with an `r`-successor in `q`.
  Ordering does not change a verdict, but under a budget it can change which pairs are cut. Serial
  CPU: `10019` and `6485` >60 s → 0.07 s, `3250` 0.51 → 0.06 s, `1707` 1.05 → 0.34 s. Classify
  gains the pair on all four (Konclude confirms it). On `6485`, `3250` and `1707` the gain is stable
  at the default budget. On `10019` it depends on the budget: 1 run in 4 at the default 5 ms, 4 in 4
  at `--pair-timeout-ms 1000`. `subclass` on the pair is fixed outright. `consistent` now decides
  10 ORE ontologies it used to leave undetermined after ~30 s (`incomplete: true`): `ore_ont_850`,
  `1397`, `2826`, `3010`, `3156`, `5834`, `8042`, `8786`, `10702`, `13954`, each in ~0.5 s.
  All 10 are consistent, and Konclude agrees. `wine` classify goes from 13.9 to 1.7 CPU-s with
  identical answers (197 rows), and it now completes within the default per-pair budget
  (`incomplete: false`, it was `true`). Cost: on a serial recheck of 183 flagged rows, four
  are slower with identical answers. `ore_ont_7610` 0.17 → 1.04 CPU-s (classify) and 0.21 → 1.14
  (consistent), `10517` classify 4.0 → 6.7, `13928` consistent 5.1 → 6.9. On `7610` the extra time
  is the different search order (blocking and matching), not computing the key. The main tableau
  (`RUSTDL_HYPERTABLEAU=0`) still stalls on the pair.

### Changed
- **`instance` retries a decision-depth cut once on the deep path, so it can now answer "no"
  where it said `unknown` (#510, 2b).** When the bounded probe of a single instance query ends
  at the 256-level depth limit (`depth_capped`), or a budget cuts it after it had hit that
  limit (#510 C's `depth_cap_hit`), it is retried with the deep, anywhere-blocking
  probe that `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` runs, under a new budget
  `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` (default 60,000 ms; `0` turns the retry off) and the
  node cap in force: the single-query cap (`RUSTDL_QUERY_MAX_NODES`) for the CLI and Python,
  the default cap (`RUSTDL_MAX_NODES`) for a library caller that does not take
  `single_query_node_cap()`.
  - **Who gets it:** CLI `instance`, `is_instance_of` / `is_instance_of_reporting` and Python
    `is_instance_of`. Not `instances`, `instances-expr`, `realize`, `justify` or `repair`, which
    report the cut as before (`justify` would pay one budget per QuickXplain step). No batch
    or loop inside rustdl reaches the retry: it runs at most once per `instance` call. A call
    whose retry never decides takes up to the budget (60 s) longer than before; one whose retry
    answers "yes" just inside it also runs the #369 lazy check (`RUSTDL_CONSISTENCY_FALLBACK_MS`,
    10 s), so the bound is about 70 s over prep. A caller that loops over `is_instance_of*` or
    the CLI pays it once per call and can lower or turn off `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS`
    (`scripts/cross-command-laws.py` sets 20 s, below its 30 s call cap).
  - **Outcomes:** a decided retry is the answer, with no cut flag and a CLI note. A retry cut by
    its budget or the node cap stays `unknown` (exit 3, `incomplete`, `depth_capped` false), and
    the CLI says to raise `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS` or `RUSTDL_QUERY_MAX_NODES`. A
    budget cut with no depth-cap hit is not retried.
  - **New:** `InstanceFlags::depth_fallback` (`InstanceDepthFallback::NotRun` / `Decided` /
    `Cut`). Both types are `#[non_exhaustive]`, so this adds a field without breaking callers.
  - **Behaviour change when the retry ends in `NoVerdict`** (its saturation stalls, or the
    deep search bails at its own 1,000,000-level limit): #462's likely-bug signal, reported
    as `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` reports it. Where the depth cut used to be a plain
    cut (`Ok(false)` with `incomplete`; Python `False` with a warning), `is_instance_of` /
    `is_instance_of_internal` now return `Err(NoVerdict)`, Python
    `is_instance_of` raises `RustdlError`, and CLI `instance` prints `unknown` with #449's
    "likely a reasoner bug" note (exit 3), after a note that the retry ran.
  - **Python:** a retry cut by its budget gets its own `IncompleteQueryWarning` text naming
    `RUSTDL_INSTANCE_DEPTH_FALLBACK_MS`.
  - **The trigger depends on timing only for a probe with no hit:** a probe that reaches early
    abandon (32 cap hits) is `depth_capped`, and one whose deadline comes first after at least
    one hit is `depth_cap_hit`; both are retried. Only a probe whose deadline comes before its
    first hit stays a plain budget cut, so under heavy load a pair can still stay `unknown`. See
    `docs/known-limitations/bounded-probe-depth-cap.md`.
  - **Measured** on the per-query census's 3,566 `instance` calls (ORE files), at a 10 s
    budget. Under load (8 lanes), 252 calls changed from `unknown` to "no". On a quiet core
    (3 interleaved reps of every call the base depth-capped, 263), 253 did, by majority (one,
    on `ore_ont_12698`, in 2 of 3 reps). The other 10, all on `ore_ont_13113`, were cut at 10 s
    and answer "no" at 30 s, in 19.8–26.0 CPU-s for the whole call (one run each, quiet core);
    the 60 s default is the smallest round budget with at least 2x slack over them. The budget
    is wall-clock, so under load these can still be cut (`unknown`, never a wrong answer).
    HermiT and Konclude both refute every one of these "no" answers. There is no new "yes", no
    changed answer and no answer lost. Extra CPU per retried call: median +0.69 s, p90
    +3.03 s; a retry decided within 10 s took at most +4.99 s, and 13113's ten take about
    20–26 s at the default.
  - **Re-measured on this base, with #510 C's hit trigger** (M0′: 3,576 census calls, 8 lanes,
    against main):
    - 293 calls change from `unknown` to "no" at the default, and 296 with early abandon off.
      Both oracles refute every one; there are 0 new "yes" and no other change.
    - Extra CPU per retried call: median +0.5 s, p90 +4.1 s, max +30.5 s.
    - **The 2x rule held on #510's census pairs but not on this tree.** The slowest retried
      calls (whole call, under load) are:
      - `ore_ont_5688` (10 calls, outside #510's census): 28.9–31.0 CPU-s, up to 34 s wall, so
        1.8–1.9x slack at 60 s;
      - `ore_ont_13113`: 21.8–23.2 CPU-s, 2.4–2.6x;
      - `f1-wine`: 18.5–19.0 CPU-s, 2.6–3.2x.
    - The default stays 60 s. A retry its wall-clock budget cuts (more likely under load)
      stays `unknown`, which is never a wrong answer.
- **`instance` and `instances` say when a probe cut by a budget had hit the decision-depth
  limit first (#510 C).** `depth_capped` (#510) covers only a probe that the depth limit itself
  ended, through early abandon's 32nd hit. A depth-bound probe whose deadline came first (early
  abandon off, or a loaded host) was reported as a plain deadline cut, with only the budget
  advice.
  - The tableau now counts depth-cap hits on every probe. The count is report-only and
    changes no search path: early abandon is untouched, and with it off nothing is armed.
    Under iterative deepening (default off), a loop that ends before its final level (a
    non-final node-cap stop, or the caller's deadline after a shallow level) keeps the shallow
    levels' hits, so the flag can over-attribute there.
  - New `InstanceFlags::depth_cap_hit`: a deadline or the node cap cut the probe after at least
    one hit. It implies `incomplete` and is never set together with `depth_capped` or
    `no_verdict` on one probe. On `instances` it is OR-ed over the individuals. On the single
    `instance` query it also triggers #510 (2b)'s deep retry (above); elsewhere it is report-only.
  - **`instance` / `instances`:** the deadline or node-cap wording adds that
    `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` may help as well as a larger budget.
  - **Python:** `is_instance_of` says the same in its `IncompleteQueryWarning`. The native
    tuple gains a last element.
  - **Not yet covered:** `instances-expr`, `realize`, `justify`, `repair` and the other Python
    calls. `classify` is unchanged: its `depth_capped_pairs` and banner do not count a hit.
    No answer changes.
- **`instance` names a decision-depth cut, and stops advising a budget that cannot recover it
  (#510).** A bounded instance probe stops at `MAX_SEARCH_DEPTH` (256) decision levels,
  directly or through early abandon (#288). The CLI said "cut (deadline, node cap or depth
  limit)" and advised a larger `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` or node cap, neither of which
  helps there. It now says which limit fired:
  - a depth cut: "hit the tableau's decision-depth limit", and that
    `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` (the deadline-free probe, which searches much deeper) is
    what helps;
  - a deadline or node-cap cut: the budget advice as before.

  `instances` reports the same way (for `instances-expr`, `realize`, `justify`, `repair` and
  Python, see the follow-up entry below). New `InstanceFlags::depth_capped`
  (report-only, implies `incomplete`). No answer changes. Found by the per-query census: on 36
  ORE files `instance` never answered "no"; on 3 of them, all 15 cut pairs answer "no" with
  `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0`, as HermiT and Konclude do.
- **`instances-expr`, `realize`, `justify`, `repair` and the Python calls name a depth cut too
  (#510 follow-up).** The surfaces that #510 left reporting a generic cut now say when an
  instance probe hit the decision-depth limit, and give the advice that helps:
  - **`instances-expr` and `realize`:** the `instances` wording. On `realize` the message adds
    that `RUSTDL_REALIZE_PAIR_TIMEOUT_MS=0` also takes the deadline off its classification step.
  - **`justify`, `justify --all` and `repair`:** before, they said "gave up (node cap,
    RUSTDL_MAX_NODES)" on a depth cut of their instance check. A depth cut now gets the depth
    wording. Other give-ups keep the node-cap wording, which now adds that an instance check can
    also give up on its `RUSTDL_REALIZE_PAIR_TIMEOUT_MS` deadline.
  - **Python:** `is_instance_of`, `instances_of`, `class_expression_instances`, `realize`,
    `materialize_inferred_class_assertions`, `materialize_existential_successors`, `justify`,
    `justify_all`, `repair` and `PreparedOntology.justify` / `justify_all` put the same
    distinction in their `IncompleteQueryWarning` text. The warning class is unchanged.
  - **New report-only accessors and fields:** `Realization::depth_capped`,
    `CeInstances::depth_capped`, `ExistentialSuccessorFlags::depth_capped`,
    `JustifyOutcome::depth_capped` and `Repairs::depth_capped`. Each implies `incomplete`.
    - `JustifyOutcome::depth_capped` and `Repairs::depth_capped` are set only on an outcome that
      is incomplete anyway; a depth cut never makes one incomplete. A cut ⊥-module check that
      the full set then decides leaves the answer definite, as before.
    - `ExistentialSuccessorFlags`, `JustifyOutcome` and `Repairs` have public fields, so a struct
      literal outside the crate must add the field (`..Default::default()` where the type has it).
    - `Realization::depth_capped` counts named individuals only, as its `incomplete` does.
      `InstanceFlags::depth_capped` counts anonymous individuals' probes too.
  - **Under `--json`, these commands carry no cut cause yet.** No answer changes.
- **`classify` closes its subsumption matrix transitively, so `is_subclass` agrees with the
  hierarchy `direct_subsumers` reports (#448).** When a pair `(a, c)` was recorded "not subsumed"
  (a per-pair deadline cut, or a trusted wedge `Sat`) while `(a, b)` and `(b, c)` were recorded
  subsumed, the two accessors disagreed; the generated net's route law R3.3 found it (default
  case 812). Every pair the closure adds is implied by recorded subsumptions, so it is sound.
  - **Output change on incomplete runs:** `direct_subsumptions` and `equivalent_groups` become
    those of the closed relation, so they can differ from earlier releases while the transitive
    closure of the answer does not. Byte-comparison baselines will see diffs on incomplete rows.
    On complete runs the matrix is already transitive and nothing changes.
  - New field `matrix_closure_added_pairs` (`classify --json`, Python
    `Classification.matrix_closure_added_pairs`), a `# matrix closure:` banner line, and a note
    under the INCOMPLETE warning. `incomplete` and `timed_out_pairs` are unchanged;
    `undecided_pairs()` drops the pairs the closure recovers.
  - Default on; `RUSTDL_CLASSIFY_CLOSE_MATRIX=0` disables it. Cost, measured on the 32 largest
    hybrid ORE ontologies (5 reps, one core): per ontology, the closure's median time is a median
    0.33%, a p95 of 0.8–1.0% and at most 1.05% of the median classify CPU; single runs reach 1.32%
    (ore_ont_12012, 41,717 classes, 181 ms), and the longest single closure is 337 ms in a 45 s run
    (ore_ont_15226). The answers equal the previous release's on all 32 (ore_ont_12698,
    budget-truncated, at a non-truncating budget), and the closure added 0 pairs on all 388 ORE
    ontologies with timed-out pairs or trusted-`Sat` refutations.
- **`prove` on an inconsistent ontology answers with the inconsistency core (#456).** Since
  #428 it searched for a minimal set entailing `SUB ⊑ SUP`, deciding the subsumption on every
  consistent subset; on `family.ofn` that did not finish in 600 s. The justification is now
  the minimal inconsistent subset that `justify <file> inconsistent` returns: minimal for the
  inconsistency, not for the subsumption. `kb_inconsistent: true` as before; if the core
  search finds nothing, the fallback is empty and `incomplete` is `true`. The cost is the core
  search's: on most inputs it is cheaper (189 measured: 433 → 200 CPU-s; family 300 s kill →
  43 s), but where the inconsistency is not `ABox`-saturation-detected a consistent subset
  probe can wait out `RUSTDL_CONSISTENCY_FALLBACK_MS` (10 s), so 3 small generated cases went
  from under 0.2 s to 10–20 s, one of them with `incomplete: true` (a probe gave up, so the
  core may not be minimal).
- **`sat-expr`, `subclass-expr` and `instances-expr`: `incomplete` now means only "a probe gave
  up" (package 2 prerequisite, #363).** It used to be set whenever the ontology was not pure EL,
  so it could not tell an answer off the EL fragment from a cut probe, against the rule the other
  query surfaces follow (#395, #220/#221). **Off-EL answers no longer set `incomplete`.** The
  other half moves to a new field, `completeness_guaranteed` (the name and meaning
  `classify --json` already uses): `true` only on the pure-EL fast path (for `instances-expr`,
  the realize saturation fast path) with nothing cut.
  - Rust: `CeVerdict::incomplete()` / `CeInstances::incomplete()` narrow to a give-up; new
    `completeness_guaranteed()` on both.
  - CLI text: on a give-up, `sat-expr` and `subclass-expr` print `unknown` and exit 3, as `sat`
    and `subclass` do; `instances-expr` prints the provable members with a stderr warning and
    exits 0, as `instances` does. The old "sound under-approximation (incomplete)" warning on
    off-EL answers is gone.
  - CLI `--json`: `completeness_guaranteed` on all three; `sat-expr --json` and
    `subclass-expr --json` exit 3 on a give-up, as `consistent --json` and `prove --json` do.
  - Python: `class_expression_satisfiable`, `class_expression_entailed_subclass` and
    `class_expression_instances` emit `IncompleteQueryWarning` only on a give-up, as
    `is_class_satisfiable` does.
  - `instances-expr` no longer runs a companion `sat` probe to compute its flag.
  - `sat-expr --json` and `subclass-expr --json` now print the #401 trusted-consistency note on
    stderr, as `prove --json` does; they printed nothing on stderr before.
- **`sat-expr`, `subclass-expr`, `instances-expr` and `instances` run under the single-query node
  cap** (`RUSTDL_QUERY_MAX_NODES`, default 500000), in the CLI and in Python (`instances_of` and
  the three `class_expression_*` functions), like `sat`, `subclass` and `instance`. They used the
  classify-wide 50000, so a named query and its expression or list form could disagree on the
  cap. This only adds answers; a query that hits the larger cap can take longer.

- **`RUSTDL_MAX_FIRST` and `RUSTDL_TOP_FILLER` are default ON (#382; `=0` reverts each).** Both
  shipped OFF in #394.
  - **`MAX_FIRST`** tries a `≤n R.C` disjunct first at a node that already meets it.
  - **`TOP_FILLER`** counts every neighbour as carrying `⊤` for the `∃`, `≥n` and `≤n` witness
    tests, and stops the choose rule branching on a `≤n R.⊤`. The choose's `¬⊤` option always
    clashed, but tagged every `⊤` label with a decision.
  - **Effect.** Together they end the main tableau's thrash on counting residuals: the
    `ore_ont_3250` `subclass` query that ran past 60 s answers in 0.03 s. Classify is mostly
    unaffected, since the wedge decides it. The gain is on `sat`, `subclass`, `realize` and
    TBox-only `consistent`.
  - **Measured with both flags on:**
    - no answer changes, wherever both arms finished, on the 1,920 classify, the 589
      verify-refutations classify, `consistent` over 1,159 ABox and 761 TBox-only ontologies, and
      `realize` over 1,159 (687 compared; the rest time out or fail in both arms);
    - 2,943 sampled `subclass` queries with 0 disagreements (2,432 answered in both arms);
    - MISSED net ΔMISSED 0, FP 0;
    - the 1,800-case `sat` fuzz against HermiT: 0 disagreements, 32 decided that timed out
      before.
- **`sat`, `subclass`, `explain` and `instance` get a larger node cap (#363 A2),
  `RUSTDL_QUERY_MAX_NODES`, default 500000 (`0` disables).** These single queries, from the CLI
  and the matching Python functions, have no bound but the live-node cap when they run without a
  deadline. At 50000, `sat` and `subclass` on the first named classes said `unknown` on 3 of 43
  measurable random ORE ontologies (`ore_ont_12414`, `318`, `9046`) that finish with a
  200k–500k cap in the same CPU time and peak RSS. The larger cap is scoped to those entry
  points (`owl_dl_reasoner::single_query_node_cap`). Library calls, classify, consistency,
  `justify`/`repair`/`diagnose`, the class-expression queries and every deadline-bounded path
  keep `RUSTDL_MAX_NODES` (50000), and an explicit `RUSTDL_MAX_NODES` governs both. The seven
  `sat`/`subclass` DNF rows in the sample are unchanged, with identical peak RSS (max 4.85 GB),
  and the issue #35 v4 reproducer still terminates.

### Performance
- **`realize`, `instance` and `instances` build each individual's told classes once per call
  (#525).** `told_classes_of` used to rescan every axiom per (individual, class) pair, plus one
  more scan per matching property assertion. On `ore_ont_5695`, `realize` drops from 56.4 to
  1.38 CPU-s (median of 5, quiet host); a file where the told path is not hot (`ore_ont_14308`)
  is unchanged. No answer changes: 74 sampled ORE files realize identically, and 8 of 10 files
  that main cannot finish within 120 CPU-s now finish, with types confirmed by main at a higher
  cap or by Konclude.
- **The main tableau's per-node clash scan and nominal guard do less work (#490, lever B).**
  Result-identical optimisations; no flag and no default changes. On wine, every per-query call
  took about 31 CPU-s after #490. A frame-pointer profile of `subclass Wine RedWine` put 31% of
  it in `concrete_domain_clash` (run on every node after every saturation pass) and 20% in
  `nominal_max_overfull` (16% via `apply_min`).
  - **B1.** `concrete_domain_clash` returns early on a node with no `∃r.F` / `≥n r.F` label whose
    filler is a data range. Every clash path of the check needs such a demand. On wine,
    17.81M of 17.86M calls are skipped.
  - **B2.** `nominal_max_overfull` first checks, from the nominal's own neighbour list, whether
    `v` is a candidate of a `≤` label, and stops counting at `n + 1`. On wine, 31.7M label walks
    are skipped.
  - Guards: in debug builds, each lever is compared with the old computation on every call.
    There are unit pins over 12 B1 and 15 B2 shapes. Sabotages S0–S8 each turn named tests red.
  - CPU on wine (median of 5 interleaved reps, pinned binaries): the five probes went from
    28.1–31.1 to 17.8–20.9 CPU-s, a cut of 33–42%. B1 alone cuts 24–34%. A third lever
    (reading `RUSTDL_DATA_COUNTING_ROLE_HIERARCHY` once per context) measured as noise once B1 was
    in place, so it was dropped.
  - The wine arm of `per_query_fp_gate` (237 calls) stays at 0 FP, 0 MISS, 0 give-up. Its total
    CPU drops from 7,301 to about 4,400–4,700 s, and the slowest call from 39.6 to under 25 s.
  - Rule and node counters equal main's on 22 deterministic inputs (wine, datatype positives,
    ORE files that reach the changed code). The one exception is a lookup counter in the edge-role
    check, which B2 lowers by design.
- **Classify's derived-equality check probes fewer pairs (#368).** #354 confirms each candidate
  individual equality with a per-pair probe (at most 64 of them). Almost all probes came back
  `Sat`, which finds no equality, and on seven SWEET ontologies the cap left 251–268 candidates
  undecided. Two changes, each behind its own flag (`=0` reverts):
  - `RUSTDL_CLASSIFY_DERIVED_SAME_PREFILTER` drops, unprobed, a pair already proved distinct: an
    asserted `DifferentIndividuals`, through equality classes, or told-disjoint told types. Such a
    pair is not counted undecided. A pair that a confirmed merge has renamed is no longer probed
    twice.
  - `RUSTDL_CLASSIFY_DERIVED_SAME_SIGNED` groups candidates by signed role. Two individuals sharing
    an object are a candidate only under a bound on the inverse role: `≤2 hasOperand` can never
    merge two units with a common operand. A bound reached through a declared inverse now counts
    too; the old id-space test missed it, so `r ≡ s⁻` with `InverseFunctional(s)` and
    `x r a`, `x r b` left `a = b` underived.

  Over the 309-ontology #354 frame, with the arms off, pre-filter only, and both on:
  - Answers (consistency, unsatisfiable classes, equivalence groups, Hasse rows) are identical on
    all 293 ontologies that finish in every arm. One more (`ore_ont_4796`) is cap-borderline, and
    its 10 serial runs (5 per arm) give the same answer.
  - `derived_same_undecided` drops to 0 on the seven SWEET ontologies and on `ore_ont_9540` (525).
    No `completeness_guaranteed` bit changes, and none can: the guarantee needs the PureEl
    fragment, which admits neither the nominals nor the property assertions this check needs.
  - CPU, 5 interleaved serial reps: the eight targets drop 10–68% (`ore_ont_11647` 14.9 → 4.8 s)
    and `ore_ont_9540` 41.9 → 33.9 s. `ore_ont_8911` rises 25.8 → 34.0 s and goes from 0 to 4
    undecided: those are the declared-inverse candidates the old test missed, and its 4 probes
    stall.

## [0.4.42] — 2026-10-25

### Fixed
- **`consistent --json` reports `wedge_clauses_refused` (#357).** #353 added this field to
  `classify --json`: the number of clauses the hypertableau wedge cannot match, which never fire.
  The consistency wedge uses the same clausifier, so a clause it refuses could leave a
  `consistent: true` with no signal. `consistent --json` now carries the same field, counted on the
  consistency wedge's clauses, separately from `incomplete` (a give-up), and the CLI warns when it
  is non-zero. Same flag, `RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED`. After #353's split no ORE ontology
  has a refused clause, so this guards against a latent gap.
- **A clause body over the wedge's variable cap is split into named branches instead of being
  silently ignored (#353), `RUSTDL_WEDGE_BODY_DECOMPOSE`, default ON (`=0` reverts).** The
  hypertableau wedge refuses a clause body with more than 8 variables, and a refused clause never
  fires, so its constraint went unenforced and `classify` could miss a subsumption with
  `incomplete: false`. Example: `ore_ont_16461` missed `Patient1 ⊑ Systemic_JIA_Patient`, from a
  sufficient condition with 15 existentials and a `≥4`. HermiT and Konclude both derive it. The
  clausifier now names each independent branch of such a body with a fresh class and rewrites the
  clause over those names. Where the body is a tree from its root, the rewrite is exact (any other
  shape is left alone and counted), and matching costs the sum of the branches rather than their
  product (the reason raising the cap was a dead end).
  Over the 1,920 ORE ontologies, 52 had such clauses (9,506 clauses); after the split, none remains
  refused. Whatever the wedge still cannot match is reported as `wedge_clauses_refused` in
  `classify --json`, the CLI, Python and the Protégé plugin
  (`RUSTDL_REPORT_WEDGE_CLAUSES_REFUSED`), separately from `incomplete`. Cost: definitions the
  wedge used to skip now run in every class's label-cache build. On `ore_ont_4903` (NEMO, 59
  definitions with 8+ nested existentials) that doubles classify CPU, with the same answers.
- **Data counting follows the data-property hierarchy (#349),
  `RUSTDL_DATA_COUNTING_ROLE_HIERARCHY`, default ON (`=0` reverts).** The tableau counted data
  values per exact property, so with `SubDataPropertyOf(q, p)`, `P ⊑ ≤1 p.DataOneOf(1 2)`,
  `a : P`, `q(a,1)` and `q(a,2)` was consistent, and a `DataPropertyRange` on `p` did not bound
  `≥2 q.xsd:string`. HermiT reports both. Now a `∀` or range on a property also filters its
  sub-properties, and a demand on a sub-property, narrowed by its filters (its own and those
  inherited from its super-properties), also counts against each super-property. Limits are not
  copied. Still missed: a decimal, double or dateTime value asserted against an enumeration
  limit (with or without a hierarchy), and `DisjointDataProperties` between sibling
  sub-properties.
- **A union of `xsd:integer` intervals is counted under data cardinality (#343).** #42 lowered
  `∀p.([0,5] ⊔ [10,15])` to an interval-set key that the counting check never decoded. So
  `≥3 p.xsd:integer ⊓ ∀p.({1} ⊔ {5})` was satisfiable with nothing dropped (also the two-axiom
  and `DataPropertyRange` forms), and as a cardinality qualifier the union dropped the axiom.
  The key now decodes to an exact union of intervals, counted with the integer range and
  enumeration buckets, and the qualifier lowers to the same key. A union with a member of
  another datatype still drops visibly. HermiT and Konclude split on these shapes, so the
  counting semantics adjudicate.
- **`consistent` no longer trusts the hypertableau's "satisfiable" when the ontology counts
  data values (#344), `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY`, default ON (`=0` reverts).**
  `a : P`, `P ⊑ ≤1 p.DataOneOf(1 2)`, `p(a,1)` and `p(a,2)` was reported consistent, where
  HermiT says inconsistent: the wedge, which answers consistency first, counts no data values.
  When some `≥n`/`≤n` over a data range occurs anywhere in the ontology, a wedge `Sat` is now
  verified by one main-tableau run, which counts, bounded by
  `RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS` (default 1000). A clash there means inconsistent;
  a give-up keeps the wedge's `consistent`, so no answer is lost. Classify's consistency probe
  does the same. On the three ORE ontologies where the run gives up (`ore_ont_9899`, `6132` and
  `6934`, all consistent per HermiT and Konclude) the answer is unchanged, at +1.0 to +2.2 CPU-s.

  Still missed, pinned, because the tableau does not count them either: decimal, double and
  dateTime enumeration limits, and an unqualified `≥n` against a range enumeration. (Values on
  a sub-property, also missed here at first, are counted since #349.)
- **An integer range and an integer enumeration on one data property are counted together
  (#334).** They were counted in separate `card_sat` buckets. So `≥2 p.xsd:integer` with
  `∀p.DataOneOf(1)` was satisfiable with nothing dropped, where HermiT says unsatisfiable. So was
  `≤1 p.DataOneOf(1 2)` with `DataHasValue(p, 1)` and `DataHasValue(p, 2)`, since `DataHasValue`
  lowers to a range point. `concrete_domain_clash` now also counts the two over `IntUnion`, a
  normalised union of integer intervals, for a property with items in both buckets.

  An enumeration mixing datatypes (still dropped) and an integer against an `xsd:decimal` limit
  remain pinned known misses. The float, decimal and date range-versus-enumeration pairs have the
  same split and are not covered by this change.
- **`≤n p.D` with a string-type `D` narrower than `xsd:string` no longer counts every string
  value (#337). A false inconsistency at default settings.** The DP-2 ABox pre-check counted an
  individual's string values against any string-family limit. `xsd:token`, `xsd:NCName`,
  `xsd:language` and facet-restricted strings are proper subsets of `xsd:string`, so
  `≤1 p.xsd:token` with `"x  y"` and `"z  w"` (not tokens) was reported inconsistent, where
  HermiT says consistent. Strings are now counted only against `rdfs:Literal`, `xsd:string` and
  `rdf:PlainLiteral`.

  `rdf:PlainLiteral` is new: `≤1 p.rdf:PlainLiteral` with two plain strings is now inconsistent,
  which HermiT and Konclude both confirm. Values that do lie in a narrower type are no longer
  counted against it, a sound miss, pinned.
- **`≥n p.D1` with `≤m p.D2` is no longer reported unsatisfiable when `D1` is not inside `D2`
  (#336). A false positive at default settings.** The D4 preprocessing compared the two counts
  per (class, property) and ignored the ranges. So `≥2 p.xsd:integer` with `≤1 p.xsd:string`
  was unsatisfiable, where HermiT says satisfiable: the limit counts no integer. It now pairs a
  demand with a limit only when the demand's range provably lies inside the limit's. Cases that
  qualify:
  - the limit is `rdfs:Literal`;
  - an integer interval or enumeration inside another;
  - integer-family types inside `xsd:decimal`;
  - the same datatype;
  - `xsd:string` or `rdf:langString` inside `rdf:PlainLiteral`.

  This keeps the genuine cases that only this pattern catches. HermiT agrees on all 25 probes,
  including `≥2 p.xsd:double ⊓ ≤1 p.xsd:float`, which also needed #332's fix.
- **A data `∀` from a separate axiom, or from `DataPropertyRange`, now bounds a data cardinality
  (#327).** `C ⊑ ≥2 p.xsd:string` with `C ⊑ ∀p.DataOneOf("a")` is unsatisfiable, and the
  tableau found it only when both sat in one `ObjectIntersectionOf`. Absorption turns a told
  `G ⊑ ∀p.D` into a role rule that fires at `p`-successors, so the `∀` never reached `C`'s label,
  which is all `concrete_domain_clash` reads. It now also reads the role rules that hold at the
  node: unguarded ones everywhere, guarded ones where the guard is in the label. HermiT agrees on
  15 of 18 probes; the other 3 are a separate, pre-existing miss (an integer range demand
  against an integer enumeration, which are counted in different buckets), pinned as known (#334).
- **Literals of the integer-derived datatypes (`"5"^^xsd:nonNegativeInteger`, `xsd:int`, …) are
  read as integers (#323).** #121 made those types work as data ranges, but every literal parser
  still matched the exact `xsd:integer` IRI, so `DataHasValue`, `DataOneOf` members and
  `DataPropertyAssertion`s carrying one dropped. `ore_ont_10391` alone dropped 1,893
  assertions; it now drops none, with an identical answer. The parsers now share
  `integer_family_literal_value`: the derived types share the integer value space, so
  `"5"^^xsd:int` and `"5"^^xsd:integer` are one value. A lexical form outside its type's range
  (`"-1"^^xsd:nonNegativeInteger`) is ill-formed and still drops, as does `xsd:unsignedLong`.
  HermiT agrees on all 12 probes rustdl decides.
- **A reverse fact through a transitive role or a role-chain leg is followed from an individual
  named by a nominal (#298), `RUSTDL_SAT_NOMINAL_COMPOSING_REVERSE`, default ON (`=0` reverts).**
  `X ⊑ ∃R.{a}`, `c S a`, `S ≡ T⁻`, `T` transitive, `c : E`, `W ≡ ∃R.∃T.E` entails `X ⊑ W`, and
  `classify` missed it with `incomplete: false`. #289 skipped such reverse facts for every
  individual because seeding them took `family.ofn` from about 9 to about 285 CPU-s. They are now
  seeded only when the subject (`a`) is named by a nominal `{a}` in a class axiom, outside any
  disjunction, or is the `SameIndividual` of one. A multi-member `ObjectOneOf` does not count:
  one enumeration of every ABox individual would otherwise name them all and bring the
  blow-up back. A second hop through an individual no nominal names is still missed (pinned).
  HermiT agrees on all 19 probes.
- **Disjoint datatype families clash across a range, `∀` or value and a `DataSomeValuesFrom` on
  the same property (#315), `RUSTDL_DKEY_FAMILY_DISJOINT`, default ON (`=0` reverts).** OWL 2 gives
  the numeric datatypes, `xsd:string`, `rdf:langString` and `xsd:dateTime` pairwise disjoint value
  spaces, but only the IEEE-vs-exact numeric pairs were seeded. So `DataPropertyRange(p,
  xsd:integer)` with `C ⊑ ∃p.xsd:string` left `C` satisfiable with `completeness_guaranteed: true`
  (also string/integer, integer/dateTime, and `∀p.xsd:integer` against `∃p.xsd:string`). Each
  family now gets one synthetic class, every datatype key `DKey ⊑ Family`, and each family pair a
  `DisjointClasses`: linear in the number of keys rather than pairwise. `xsd:integer ⊂ xsd:decimal`
  stays one family. A bare `rdf:langString` range stays out of the language-string family: HermiT
  and Konclude both read it as containing plain strings. A string range against a language-tagged
  value still clashes. Not covered: `xsd:date`, which is not in the OWL 2 datatype map and which
  HermiT rejects, and `rdf:PlainLiteral`, which is still dropped. HermiT agrees on 18 probes (12
  positives incl. values, enumerations, a facet restriction, a language-tagged literal and an
  `ABox` assertion, and 6 controls); three tests that pinned the old miss are flipped or retargeted.
- **The query surfaces error on a KB that `abox_check` or the EL saturator proves inconsistent
  (#313), `RUSTDL_QUERY_INCONSISTENCY_GUARD`, default ON (`=0` reverts).** `same`/`different`
  individuals, `disjoint_*`, the `materialize_*` functions (and so `property-values`), the instance
  queries and the class-expression queries guarded only on the `ABox` saturation. So on `c : E`,
  `E ⊑ ⊥` or `{a} ⊑ ⊥` they returned answers while `consistent` said inconsistent. They now
  return `Inconsistent` (the cheap checks: `ABox` saturation, the saturator's signal, `abox_check`,
  the reflexive empty clause; the instance queries reuse what they already compute). `justify` and
  `repair` on an `instance` query treat that as "everything is entailed", as they already did for
  property assertions. Not covered, unlike `consistent` and `realize`: an inconsistency only the
  `ABox`-seeded wedge finds (it can spend seconds on a consistent KB, which single queries should
  not pay), and an asserted non-atomic class with an unsatisfiable filler (`c : ∃R.E`, `E ⊑ ⊥`).
- **`rustdl consistent`, `realize`, `diagnose` and `justify` agree with `classify` on
  inconsistencies the EL saturator proves (#310), `RUSTDL_SAT_INCONSISTENCY_ALL_SURFACES`, default
  ON (`=0` reverts).** `classify` reads the saturator's `⊤ ⊑ ⊥` / unsat-individual signal; the
  other surfaces did not. On `InverseFunctional(r)`, `s ⊑ r⁻`, `{a} ⊑ ∃r.Y`, `Y ⊑ ∃s.Z`,
  `{a} ⊑ W`, `Disjoint(W, Z)` (inconsistent per HermiT) `classify` said inconsistent while
  `consistent` said consistent, `diagnose` blamed a class and `justify … inconsistent` found
  nothing; and `realize` on `{a} ⊑ ⊥`, or on `c : E`, `E ⊑ ⊥`, returned an empty realization.
  `is_consistent` and `is_consistent_with_timeout` now read the closure they already build, and
  `realize` errors when the classification it already runs is inconsistent (on the saturation
  fast path, also when an individual's stand-in is unsat); no extra saturation. Still not
  covered: `individuals`, `property-values`, `instances-expr` and the instance queries (#313).
- **An unsatisfiable individual makes the KB inconsistent in the EL saturator (#307),
  `RUSTDL_SAT_UNSAT_NOMINAL_INCONSISTENT`, default ON (`=0` reverts).** A named individual exists
  in every model, so `{a} ⊑ ⊥`, `a : Y ⊓ ¬Y`, `ClassAssertion(owl:Nothing, a)` or `{a}` in two
  disjoint classes is an inconsistent KB. `--saturation-only` reported `consistent: true` beside
  a non-empty `unsatisfiable` list; now it reports `consistent: false` with every class
  unsatisfiable, as it does for `⊤ ⊑ ⊥`. Default `classify` already got these right. HermiT
  agrees on 6 probes (4 inconsistent, 2 consistent controls).
- **The EL saturator reads three more things about individuals used as nominals (#302 items
  2–4).** Each is a sound miss that `classify` reported as complete, now derived; HermiT agrees on
  16 probes (7 positives, 9 controls).
  - An individual asserted into a class with a told edge to a nominal (`c : Y`,
    `Y ⊑ ∃S.{a}`, or a told sub-class of such a `Y`) is linked to that nominal, so `c` gets a
    stand-in and inherits `c S a`. Part of `RUSTDL_SAT_NOMINAL_COMPLEX_TYPES`.
  - A nominal on either side of a class axiom is read through its stand-in: `{a} ⊑ C` as
    `N_a ⊑ C`, `Y ⊑ {a}` as `Y ⊑ N_a`, so `EquivalentClasses({a}, Y)` makes them equal.
    `RUSTDL_SAT_NOMINAL_EQUIV`, default ON (`=0` reverts). A nominal used only this way does
    not start the nominal reach over the `ABox`: on `ore_ont_15846` one `Subset ≡ {x}` did,
    taking saturation from 0.1 s to 22 s for an identical answer.
  - A top-level `∃S⁻.E`, on either side, uses the #296 stand-in `InvExKey(S, E)`. Part of
    `RUSTDL_SAT_NOMINAL_INVERSE_EXISTS`.
- **The EL saturator reads class assertions of individuals used as nominals in full (#302),
  `RUSTDL_SAT_NOMINAL_COMPLEX_TYPES`, default ON (`=0` reverts).** Before, only the atomic
  operands of `ClassAssertion(C, a)` reached the saturator, and an individual tied to a `TBox`
  nominal only through a class assertion (`c : ∃S.{a}`) got no stand-in. With
  `X ⊑ ∃R.{a}`, `c : ∃S.{a}`, `c : E`, `W ≡ ∃R.∃S⁻.E`, `classify` missed `X ⊑ W` with
  `incomplete: false`. Now `ClassAssertion(C, a)` is lowered as the told `N_a ⊑ C`, exactly
  like `A ⊑ C` for a named `A`: existentials, `≥n`, `∀` keys and negated atomics. A nominal
  inside an asserted class links the two individuals for reachability, as a property assertion
  does. In `classify` the wedge already read most of these shapes (#281); the gain is on the
  `∃S⁻` route of #296 and in the saturation-only answer. HermiT agrees on 19 probes: 10 positives
  and 9 controls (unions, `∀`, `≤1`, negated edges, other individuals and fillers).
- **`classify` follows an inverse existential `∃S⁻.E` through property assertions of
  individuals used as nominals (#296), `RUSTDL_SAT_NOMINAL_INVERSE_EXISTS`, default ON (`=0`
  reverts).** `X ⊑ ∃R.{a}`, `c S a`, `c : E`, `W ≡ ∃R.∃S⁻.E` entails `X ⊑ W`, and `classify`
  missed it with `incomplete: false`. The same KB with a named inverse of `S` was derived (#289).
  The EL saturator did not lower an `ObjectInverseOf` filler, and the wedge does not see these
  assertions (`RUSTDL_CLASSIFY_NOMINAL_OPA` is off on cost). `∃S⁻.E` inside a filler now gets a
  stand-in class, derived for `a` from an edge `c S a` (or on a sub-role of `S`) between
  individuals with `c` in `E`. Only individuals count, on both ends: a class with an `S`-edge to
  `{a}` may be empty, and a class target has many instances. HermiT agrees on 11 probes: 5
  positives (sub-role, a derived type, an assertion written through the inverse, two inverse
  steps) and 6 controls.
- **The EL saturator derives `≥n R.B` from `n` existentials with provably distinct fillers
  (#297), `RUSTDL_SAT_DISTINCT_MIN`, default ON (`=0` reverts).** `X ⊑ ∃R.{a}`, `a S b`,
  `a S c`, `DifferentIndividuals(b, c)`, `W ≡ ∃R.(≥2 S)` entails `X ⊑ W`, and `classify` missed
  it with `incomplete: false`. Two gaps: an unqualified `≥n R` (n ≥ 2) did not lower at all, so
  its axiom was dropped; and nothing derived a `≥n` key from successors. Now:
  - an unqualified `≥n R` gets a `MinKey` like the qualified one (#270);
  - a left-hand `≥n R.B ⊑ C` (the `⊒` half of `W ≡ ≥2 R`) is lowered;
  - `x ⊑ ∃r₁.T₁ ⊓ … ⊓ ∃rₙ.Tₙ` with every `rᵢ ⊑ R`, every `Tᵢ ⊑ B` and the `Tᵢ` pairwise
    distinct gives `x ⊑ ≥n R.B`. Fillers are distinct when some class of one is disjoint from some
    class of the other, or when they are nominals of `DifferentIndividuals`.
  HermiT agrees on 17 probes: 9 positives, including qualified, sub-role and `n = 3` cases, and
  8 controls.
- **The main tableau re-saturates at a `Sat` leaf and branches over `≤n` merge pairs (#294,
  #293), `RUSTDL_SAT_LEAF_RESATURATE` and `RUSTDL_MAX_CHOICE_POINT`, both default ON (`=0`
  reverts).** `apply_max` counted `≤n` witnesses before they carried the qualifier, and a search
  ending with no further pass returned `Sat`. So `A ⊑ ≤1 s.C ⊓ ∃s.(C ⊓ ∀p.X) ⊓ ∃s.(C ⊓ ∃p.¬X)`
  was reported satisfiable; HermiT says unsat. Fixing that exposed the second bug: `apply_max`
  committed to the first merge pair that did not clash at once, so a pair that clashed only after
  generation made a satisfiable class read unsat. The two fixes ship together because either
  alone is wrong.
- **`≥n R.C` counts existing witnesses only if they are already pairwise distinct (#304),
  `RUSTDL_MIN_FRESH_WITNESSES`, default ON (`=0` reverts).** Otherwise it makes `n` fresh
  witnesses. Before, a later `≤m` that had to merge two counted witnesses read a satisfiable class
  as unsat. Past 32 candidate witnesses the rule only counts.
- **`apply_max` merges the newer node into the older one and gives its `⊥` precise deps (#288),
  `RUSTDL_MAX_MERGE_KEEP_OLDER` and `RUSTDL_MAX_PRECISE_BOT`, default ON (`=0` reverts).** A
  regression since v0.4.40: `sat PMD_0010100` on a 10-axiom PMD core no longer terminated. A
  functional role reached through an inverse merged a predecessor into a fresh successor, which
  made a node a never-blocked root. The `⊥` from a fully rejected trial merge also carried every
  active decision, so no back-jump could pass it.
- **`rdfs:Literal`, `xsd:boolean` and `xsd:anyURI` data ranges are no longer dropped (#314).**
  `rdfs:Literal` is the top data range. `xsd:boolean` and `xsd:anyURI` get their own value buckets
  (bare `xsd:boolean` is exactly `{false, true}`) and join the datatype families of #315.
- **`rdf:PlainLiteral` data ranges and literals are no longer dropped (#322).** It is read as
  `xsd:string ∪ rdf:langString`; a literal typed `rdf:PlainLiteral` splits at its last `@`.
- **`xsd:boolean` and `xsd:anyURI` are counted under data cardinality (#325).** `≥3 p.xsd:boolean`
  is unsatisfiable, as HermiT says. Each has its own counting bucket, so neither is counted
  against a `≤n` over strings.
- **`xsd:double` is counted apart from `xsd:float` under data cardinality (#332).** Soundness
  fix (false unsat). Both datatypes shared one counting bucket, so a `≤n` over `xsd:double` also
  limited `xsd:float` values: `≤0 p.xsd:double` with a float value came back unsatisfiable through
  `sat` and `classify`, where HermiT says satisfiable. The two value spaces are disjoint in OWL 2;
  each now has its own interval and enumeration buckets.
- **`card_sat`'s packing no longer depends on demand order (#326).** With `=1 p.{1,2}`, `∃p.{1}`
  and `∃p.{2}`, a broad demand taken first hid the two disjoint ones, and the class came back
  satisfiable. A second greedy pass, smallest capacity first, now runs under each limit; each pass
  is sound alone.

### Performance
- **Main tableau, toward dependency-directed undo (#288).** None of these change an answer, except
  that under a deadline, less work per call can change which probes time out:
  - forced `≤n` merges carry precise deps unless a witness pair is distinct, which restores
    back-jumping across them (PMD core `PMD_0020213`: no answer in 300 s → 48 CPU-s);
  - `saturate` re-runs rules only on nodes a full pass could find work on, in the full pass's
    order (`RUSTDL_INCREMENTAL_SATURATE`, default ON, `=0` reverts);
  - the blocking check looks up nominal concepts instead of scanning labels (−3 to −5.5%
    instructions on PMD);
  - preparation for selective undo, with decision traces identical to before: choice-point merges
    and failed-disjunct complements record full deps (+0.6 to +2.4% instructions), and the search
    runs on an explicit frame stack.

## [0.4.41] — 2026-10-20

### Added
- **The EL saturator reads `∀` through any filler and derives `∀`-monotonicity (#180),
  `RUSTDL_SAT_FORALL_KEYS`, default ON (`=0` reverts).** A `∀R.F` inside an `∃` filler made the
  saturator drop the whole axiom, and its `∀` keys took only an atomic `F` with told
  monotonicity edges. With the flag on, `∀R.F` gets a key for any filler the saturator can
  lower, inside fillers too. When the fixpoint derives `F₁ ⊑ F₂`, it also derives
  `∀R.F₁ ⊑ ∀R.F₂`. `∀` is monotone, so the rule only adds entailed subsumptions, provided the
  filler's class denotes exactly the inner concept: nothing keyed on a role outside the filler is
  folded in, and a filler containing `≥n` with `n ≥ 2` is not keyed.
  `ore_ont_778`: `KoalaBear ⊑ HerbivoreAnimal` and `Shark ⊑ CarnivoreAnimal` are now derived by
  saturation instead of being missed. MISSED goes 2 → 0 and FP stays 0 against the Konclude ∪
  HermiT oracle (630 = 630); the tableau needs ~44 s per pair there. Two-arm `classify` sweep over
  the 128 ORE ontologies with a `∀` or complement inside a filler, `=0` vs default on main after
  #270 (which interacts through `≥n` inside `∀` fillers), 60 s cap, single thread: 108 identical,
  18 time out in both arms, `ore_ont_778` the only answer change, and one cap-boundary flip
  (`ore_ont_4796`: 56.1–57.1 vs 55.6–59.0 CPU-s serially, identical answers in 3/3 runs). The
  same sweep before #270 gave 109 / 17 / `ore_ont_778`. Missed-entailment net (400 ontologies, Konclude ∪
  HermiT oracle): FP 0 in both arms, MISSED 15 → 13; the one pair the flag-on arm lost
  (`ore_ont_1509`) is identical in both arms over 3 serial runs each. Shipped OFF in #269 and
  flipped ON on that evidence. Skipped while proofs are recorded (`prove`).
- **The wedge pins the new edge into edge-triggered clause matches, `RUSTDL_HYPER_EDGE_PIN`,
  default ON (`=0` reverts).** An edge event re-matched every Horn clause with a body atom on
  the edge's role from scratch. Over 227 ORE ontologies, 94–96% of those bindings did not use
  the new edge, so they had already been found when their last fact arrived. With the flag on,
  only bindings in which the new edge fills a role atom (read forwards or backwards) are
  enumerated. Clauses still fire at the same nodes, so the flag can only drop bindings that
  don't use the edge. `rustdl consistent` over the same 227, single thread, default budget:
  6 ontologies go from undetermined to consistent, none the other way, and no answer changes.
  With a 60 s budget, `ore_ont_14375` decides in 10.4–11.6 CPU-s instead of 16.1–16.5, and
  `ore_ont_10127` in 24.3–29.1 instead of 39.2–45.7. Two-arm `classify` sweep over all 1,920
  ORE (60 s cap, single thread): 1,752 of 1,753 ontologies that finish in both arms give the same
  answer; 3 that timed out now finish (`ore_ont_13647`, `2232`, `3562`); none goes the other way.
  The one difference, `ore_ont_12698`, is cut by the per-pair budget and gives a different answer
  on every run of either arm (6 distinct answers in 6 serial runs). Missed-entailment net (400
  ontologies, Konclude ∪ HermiT oracle): FP 0 in both arms, no ontology loses a pair, MISSED
  29 → 8, all of it `ore_ont_12698`. Two ontologies the flag-on net arm failed to finish under
  parallel load, `ore_ont_13723` and `2232`, give identical answers in both arms in 3 serial
  runs each (44–54 CPU-s either way).
- **Branch saves share the wedge's nodes copy-on-write, `RUSTDL_COW_NODES`, default ON
  (`=0` reverts).** Each branch save deep-copied every node's label lists, and every live
  snapshot kept its copy, so peak RSS grew with branch depth. `ore_ont_3077` reaches branch level
  221 over ~7,000 nodes: about 5.4 MB per snapshot, about 1.2 GB at peak. With the flag on, a save
  shares the nodes and a write copies only the node it touches. Reads touch no reference count.
  The fields `is_blocked` filters candidates on (order, parent, label count, `label_sig`) are
  mirrored in a contiguous array, so blocking checks do not follow a pointer per candidate.
  `rustdl consistent ore_ont_3077` (single thread, 60 s consistency fallback): peak RSS
  1,498 → 157 MB, same verdict, same CPU. `classify` CPU-s medians over 3 interleaved reps
  (single thread, default budget): `ore_ont_2313` ×0.68, `2182` ×0.70, `6272` ×0.73, `14375`
  ×0.78, `16481` ×0.83, `6792` ×0.90, `13078` ×0.93, `10127` ×0.96, `10073` ×0.98, wine ×1.00.
  The class hierarchy is identical across all runs of every one, and unbudgeted outputs match
  main's on all 9 tried. With the default budget, `ore_ont_6272` completes where main stops
  incomplete. Two-arm `classify` sweep of the final build over all 1,920 ORE (60 s cap, single
  thread, flag on vs main): every ontology both arms finish gives the same answer, apart from two
  the per-pair budget truncates in both (`ore_ont_12698`, `8666`), which agree at
  `--pair-timeout-ms 1000` in 3 reps per arm. Of the 3 outcome flips, `15108` (57.8–71.3 →
  40.3–43.6 CPU-s) and `934` (62.5–66.5 → 48.7–55.0) are real wins and `16008` is flat at the
  cap. The 12 rows the sweep flagged as slower are flat on a serial CPU-time recheck (worst
  `13964`, ×1.11 / +0.14 s). Peak RSS geomean ×0.94. Before the contiguous array was added,
  `ore_ont_5107` looked 2× slower while running the same 143G instructions: its hot loop is
  byte-identical and only its code alignment differed. With the flag off the nodes are still
  boxed, so `ore_ont_3077` peaks at 1,609 MB, 7% above main.

### Changed
- **The main tableau tries a `∀` disjunct first, `RUSTDL_FORALL_FIRST`, default ON (`=0`
  reverts) (#288, progress only).** A definition `D ≡ ∃R.C` leaves `∀R.¬C ⊔ D` on every node, and
  the tableau tried the atomic `D` first. That fires `D ⊑ ∃R.C`, which builds a successor carrying
  the same disjunctions, so the model grew until blocking stopped it. The `∀` disjunct builds
  nothing and is now tried first at a node with at most 3 `R`-successors. With more successors it
  keeps its old place, because it pushes its filler into every one of them. Only the order of
  branches changes. On #288's 6-axiom PMD core, `sat` of a class with no axioms of its own went
  from 361 nodes and 3.9 CPU-s to the root alone and 0.01 s; `PMD_0020213` now finishes
  (39–44 CPU-s), and `PMD_0010100` still does not. `is_blocked` is also memoised per graph
  state (a counter the trail bumps on every change), about 6% on `PMD_0020213`; debug builds
  re-check every cache hit. Two-arm ORE sweep, 1,920 ontologies: 4 finish only with the flag on,
  none only with it off, no answer changes.
- **A large `≥n` no longer costs O(n² · |≠|) in the wedge.** Generating the n fresh successors of
  a `≥n` head recorded each pair as distinct through a duplicate check that scanned the whole `≠`
  store, though fresh nodes cannot appear in it. `ore_ont_5107` spent 97% of its run there: at
  the default 5 ms per-pair budget its timed-out pairs overran their deadlines ~50×, and the run
  took 8.0–11.4 CPU-s and reported incomplete. It now takes 0.17–0.20 CPU-s and completes, with
  the same 47 subsumptions. Two-arm `classify` sweep over all 1,920 ORE (60 s cap, single
  thread): answers identical wherever both arms finish, no other ontology faster or slower on a
  serial CPU-time recheck of every flagged row.
- **The wedge skips node writes that change nothing (#272 follow-up).** Re-adding a present label,
  re-folding a covered dependency and re-excluding an excluded class now check through a read,
  so a node a branch snapshot shares is not copied for them. Unbudgeted instructions −3.3% on
  `ore_ont_2313`, flat elsewhere.
- **A branch restore undoes the wedge's NN-rule index with a log instead of a copy (#255
  follow-up), `RUSTDL_NN_UNDO_LOG`, default ON (`=0` reverts).** Each branch save used to copy
  the whole index, and an index first built inside a branch was thrown away by its restore, so
  the next branch scanned every node again to rebuild it. Now the index records each holder it
  adds, a restore removes the ones its branch added, and an index built inside a branch is
  kept. Labels only grow along a branch, so a kept index can list extra nodes but never misses
  one, and every lookup checks the current labels, as the scan does. Unbounded `classify`,
  single thread, same binary with the flag the only difference: outputs identical on all
  8 ontologies tried; `ore_ont_2182`, `16481` and `6272` run 2.5% fewer instructions, and
  `10073` and `6792` are unchanged.

- **The wedge's double-blocking check rejects most candidate blockers without walking their
  labels.** Each wedge node now keeps a 64-bit signature of its labels (bit `c mod 64` per class).
  Before the two subset walks, a candidate is skipped if its label list is shorter than the
  blocked node's, or if the blocked node's signature has a bit the candidate's lacks. Either
  test is checked for the node pair and for the parents. Both follow from `L(n) ⊆ L(m)`, so
  the verdict cannot change; whenever the signature rejects a candidate, debug builds re-run
  the skipped walks and check they would have failed. On `ore_ont_14375` and `10127` the blocking loop had made 143 M and 142 M
  label comparisons. Median CPU-s over 6 interleaved runs, edge pin on, identical answers in
  every run: `consistent` on `ore_ont_14375` 10.64 → 8.69 (−18%) and on `10127` 26.89 → 22.93
  (−15%), with a 60 s budget; `classify` on `ore_ont_2313` 9.26 → 7.40 (−20%); `wine` flat.
  `rustdl consistent` over 227 stall ontologies at the default budget: 3 more decided
  (`ore_ont_13233`, `14375`, `14556`, all consistent), none lost, no answer changes.

### Fixed
- **The main tableau no longer fires rules on a node a merge has removed (#284).** After a merge
  the removed node's edges belong to the surviving node, so its `∃`/`≥n` labels looked
  unsatisfied and it built fresh successors. When the merge folded an ancestor into a
  descendant, the new chain was merged again, without end. `X ⊑ ∃R.T`, `T ⊑ ∃S.B`, `R⁻ ⊑ F`,
  `S ⊑ F`, `F` functional made `sat X` and `subclass X T` run indefinitely; both now answer at
  once. Such nodes are skipped by saturation, the deferred-`⊔` sweep and both branch choices.
  The same mechanism was behind the issue #35 v4 reproducer with `RUSTDL_DOMAIN_ABSORPTION=0`
  and the residual-free nominal cycle `Q ⊑ ∃p.{b}`, `{b} ⊑ Q`; both now terminate.
- **An inverse-functional role is enforced when its assertions are on a sub-role (#290).**
  `InverseFunctional(G)`, `S ⊑ G⁻`, `a S b`, `a S c`, `DifferentIndividuals(b, c)` is
  inconsistent (`b G a` and `c G a` force `b = c`), and HermiT and Konclude say so; `rustdl
  consistent` and `classify` both said consistent. The `≤1 G⁻` bound that drives the merge is
  emitted only where a merge can happen (`inv_func_merge_consumable`, which keeps it off three SIO
  ontologies it slows 19–47×), and that check looked for assertions on `G` itself only. It now
  also counts assertions on any role in `G`'s signed sub-role closure (a sub-role of `G` or of
  `G⁻`, in any spelling). The same KB with the inclusion written `S⁻ ⊑ G`, and the forward
  `S ⊑ G` with edges into one individual, were wrong the same way and are fixed too; both
  consistent controls stay consistent. The three SIO ontologies convert to byte-identical
  internal ontologies, so they stay excluded.
  `RUSTDL_INVERSE_PAIR_FUNC`'s `ABox` fixture (`InverseFunctional(R)`,
  `InverseObjectProperties(R, S)`, assertions on `S`) is this same shape and is now decided with
  no flag. The flag stays: with no assertion (`C ⊑ ∃S.A ⊓ ∃S.B`, `A`, `B` disjoint) the gate still
  declines the bound and the default misses `C`'s unsatisfiability, which the flag finds.
- **`classify` reads more of the property assertions of individuals used as nominals (#279),
  under `RUSTDL_SAT_NOMINAL_EDGES`.** Two additions to #282's saturator seeding, each adding only
  entailed facts:
  - for an edge `a S c`, the reverse fact `c T a` for each minimal named `T` with `S⁻ ⊑ T` (a
    declared inverse, symmetry, or `S ⊑ T⁻`), so `T`'s domain and range reach the right
    individual. Not for a `T` under a transitive role or a role-chain leg: those facts let the
    saturator materialise relation closures over every reached individual, which took
    `family.ofn` from 10 s to 238 s (a symmetric `S`'s own reverse edge is kept);
  - the equalities functional and inverse-functional roles force between asserted successors,
    including through super-roles and `S ⊑ T⁻`, starting from asserted `SameIndividual` and
    closed under each other, as `NomKey(b) ≡ NomKey(c)`.

  Four shapes that `classify` missed with `incomplete: false` are now derived:
  - a domain through an inverse super-role;
  - an inverse-functional merge;
  - types flowing onto a nominal from a functional merge;
  - two nominals made equal by a functional role.

  HermiT agrees on 73 probes: 0 FP. Still missed:
  - inverse uses written with `ObjectInverseOf` (`∃S⁻.E`), which the saturator does not read;
  - `≥2` over two `DifferentIndividuals` successors, which the saturator does not key for an
    unqualified `≥n`;
  - reverse uses of an edge through a role under a transitive role or a chain leg (above).
- **An unbounded classify no longer depends on host load to finish,
  `RUSTDL_UNBOUNDED_LABEL_CACHE`, default ON (`=0` reverts).** With no per-pair timeout and no
  global deadline (the library's `classify()`, the CLI's `--pair-timeout-ms 0`, Python's
  `per_pair_timeout_ms=0, global_deadline_ms=0`, Python's `materialize_*`, and `diagnose`/`report`
  in the CLI and Python, which classify internally), each per-class
  label build was still capped at 30 s of wall time. A class that missed the cap lost its labels,
  and its pairs fell through to the per-pair search, which in this mode is unbounded and on hard
  inputs far more expensive than the build. So a busy host could turn a fast run into one that
  did not finish: the `phase_attribution` test binary ran for ~32 h at ~1,500% CPU. Label builds
  are now uncapped in a fully unbounded run; a global deadline or `RUSTDL_LABEL_CACHE_TIMEOUT_MS`
  still bounds them. On that test's fixture, the release binary squeezed onto one core with 128
  threads finishes in 35.9 s with the flag on and is still running at 600 s with it off (how much
  load it takes to cross the cap depends on the host; a review run needed two such instances). Two-arm
  sweep at `--pair-timeout-ms 0` over the 393 missed-net ORE ontologies, 60 s cap: 374
  identical, 17 time out and 2 fail to parse in both arms, no answer changes, wall 1,689 →
  1,597 s.
- **`classify` follows property assertions of individuals used as nominals (#279),
  `RUSTDL_SAT_NOMINAL_EDGES`, default ON (`=0` reverts).** With `X ⊑ ∃R.{a}`, `a S c`,
  `c : E` and `W ≡ ∃R.∃S.E`, `classify` missed `X ⊑ W` with `incomplete: false`; Konclude and
  HermiT derive it. #281's wedge clauses for property assertions (`RUSTDL_CLASSIFY_NOMINAL_OPA`)
  are generating and stay default OFF: on `ore_ont_13805` they cost 0.09 → 5.8 CPU-s even
  without following edges past the nominal individuals. The EL saturator now reads those edges
  instead. For every individual reached from a `TBox` nominal along property assertions and
  `SameIndividual` (up to 10,000 individuals), it seeds `NomKey(a) ⊑ ∃S.NomKey(c)` (both ways for
  a symmetric `S`), the ranges of `S` and its super-roles on `c`, `NomKey(a) ≡ NomKey(b)` for
  `SameIndividual`, and any `⊤ ⊑ C` on each reached individual. Every seeded fact is asserted or
  entailed directly, so it only adds entailed subsumptions. It also derives the cyclic case
  (`a S c`, `c S a`, a deep `∃S.∃S.∃S.E`) that the wedge's blocking cuts. `prove` cites the
  property and class assertions behind these facts. Only forward existential uses are covered.
  The remaining misses are listed in the entry below.
  The cap is not reported when it is hit. HermiT agrees on 65 probes: 0 FP, and the misses are
  the ones above. On the 9 ontologies where the wedge clauses were slowest, CPU and answers are
  unchanged. Two-arm `classify` sweep over the 376 ORE ontologies with a nominal and a property
  assertion or `SameIndividual`, one binary with the flag the only difference, 60 s cap: 355
  identical, 12 time out and 8 fail to parse in both arms, no answer changes (`ore_ont_8911` read
  269 vs 271 rows under load and is 271 in both arms serially); wall flat.
- **`prove` flags a proof its cited axioms cannot complete.** A step whose rule applies an
  axiom but has none recorded, or a premise with no recorded derivation, printed as if the proof
  were whole. The text output now marks such a step `[no axiom recorded]` or adds an
  `(unproved)` line, and ends with `# WARNING: proof incomplete`. `prove --json` gains
  `proof_complete` (`null` without a step proof) and, per node, `axiom_missing` and
  `unproved_premises`. A missing `C ⊑ C` premise on a class the saturator introduced is
  reflexivity and is not flagged. Seen in the inverse-functional merge (`X ⊑ ∃R.T`,
  `T ⊑ ∃S.B`, `R⁻ ⊑ F`, `S ⊑ F`, `F` functional, which never records its axioms), in a
  told subsumption from a nominal enumeration, and in wine's `∀`-monotonicity steps
  (`∀hasFood.BlandFish ⊑ ∀hasFood.Fish`): 15 of 60 wine proofs are flagged. 124 proofs over
  pizza, ro and sulo are complete. Other genuine gaps it now shows: a domain written as a GCI
  (`∃r.⊤ ⊑ C`), a `⊤ ⊑ C` axiom, and transitive nominal propagation. A conjunction a functional
  merge creates at runtime is now registered and its projections recorded as the new
  `SyntheticDefinition` rule, so its proofs render (it printed as `synthetic#N`, and
  `prove --json` failed on it) and are not flagged. `--verify-proof` checks each step's rule
  application, not its citations, so it can pass on a proof the new warning marks incomplete.
- **`prove` cites every axiom an existential-trigger step rests on.** Three gaps left a
  proof's axiom list short of a justification. (1) The inverse-`∀` steps (#180, #274) cited none
  of the role axioms that make the edge's role a sub-role of the inverse (`InverseObjectProperties`,
  `SymmetricObjectProperty`, a sub-role or equivalence), nor, for `∀R.{a₁…aₙ}`, the members'
  class assertions and the told subsumptions to the derived class. (2) Any trigger firing on an
  edge of a sub-role of its own role did not cite that inclusion. (3) #180's atomic `∀` key had
  no definition, so `prove --json` refused to render a proof that used it. Proof recording only;
  `classify` is unchanged.
- **`classify` derives `C ⊑ D` through an inverse role into a top-level `∀R.{a₁…aₙ}` (#274),
  `RUSTDL_SAT_INVERSE_FORALL_NOMINAL`, default ON (`=0` reverts).** With `A ⊑ ∀R.{a}`,
  `S ≡ R⁻`, `C ⊑ ∃S.A` and `a : D`, `classify` returned no rows and reported
  `incomplete: false`, while Konclude, HermiT and rustdl's own `subclass` derive `C ⊑ D`. The
  saturator's inverse-`∀` rule (#180) visited only atomic-filler keys, never the nominal-set key.
  It now also emits `∃S.Key(R,{a₁…aₙ}) ⊑ c` for each class `c` that every member is asserted to,
  closed under told subsumption. That weakens the disjunction `{a₁…aₙ}` to what the members
  share, so it only adds entailed subsumptions; a member with no asserted type emits nothing.
  Konclude and HermiT agree on 5 probes, including 3 FP guards (a type of one member only, an
  untyped member, a forward edge), and on 24 review probes (keys seeded through a functional role
  or `≤1`, symmetric and equivalent-inverse roles, `ObjectHasValue` and range-folded edges), with
  no false positive. `RUSTDL_SAT_INVERSE_FORALL=0` disables this rule too. The same shape over
  an inverse role, `A ⊑ ∀R⁻.{a}`, is not keyed by the saturator; the classify wedge derives it
  since #277. Two-arm `classify` sweep over the 26 ORE ontologies with
  a `∀` over `ObjectOneOf` and a polarity axiom (a superset of where the rule can run), 60 s cap,
  single thread: 25 identical answers, 1 timeout in both arms, no answer changes; wall flat.
- **`classify` reads class assertions about individuals used as nominals (#277),
  `RUSTDL_CLASSIFY_NOMINAL_TYPES`, default ON (`=0` reverts).** With `A ⊑ ∀R⁻.{a}`,
  `C ⊑ ∃R.A` and `a : D`, `classify` returned no rows and reported `incomplete: false`, while
  Konclude, HermiT and rustdl's own `subclass` derive `C ⊑ D`. The classify wedge's clause set
  carried no `ClassAssertion`, so a node it labelled `{a}` never got `a`'s types; only the
  consistency cache encoded them. It now adds `{a} ⊑ C` for every `ClassAssertion(C, a)` whose
  individual occurs as a nominal in some concept, for `C` atomic, a nominal, or a conjunction of
  those. That is the assertion itself, so it only adds entailed subsumptions. Konclude and HermiT
  agree on 24 probes (0 FP, 0 missed). Two-arm `classify` sweep over the 435 ORE ontologies with
  both a nominal and a class assertion, one binary with the flag the only difference, 60 s cap:
  401 identical, 24 time out and 8 fail to parse in both arms, 1 budget-truncation difference
  (`ore_ont_12698`), and one gain, `ore_ont_1461`, which now derives a Konclude-confirmed
  subsumption through `X ⊑ {planar}` and `planar : Y`. CPU time is flat on the rows that read
  slower under the parallel sweep.
- **`classify` reads `SameIndividual` and complex class assertions about nominal individuals
  (#279), `RUSTDL_CLASSIFY_NOMINAL_SAME`, default ON (`=0` reverts).** With
  `SameIndividual(a, b)`, `b : E`, `K ≡ ∃R.E` and `X ⊑ ∃R.{a}`, `classify` missed `X ⊑ K` and
  reported `incomplete: false`, while Konclude, HermiT and rustdl's own `subclass` derive it.
  The classify wedge now gets `{a} ⊑ {b}` and `{b} ⊑ {a}` for each equality, and the
  individuals whose facts it reads are those used as nominals plus everyone equal to them. Class
  assertions are now encoded as the GCI `{a} ⊑ C` before clausifying, as the consistency cache
  does, so a complex asserted class (`∃S.E`, `¬B`, …) is read too, under
  `RUSTDL_CLASSIFY_NOMINAL_TYPES`. Property assertions, `{a} ⊑ ∃S.{c}` and `{c} ⊑ ∃S⁻.{a}`, are
  behind `RUSTDL_CLASSIFY_NOMINAL_OPA`, default OFF (`=1` enables): those clauses generate
  nodes, and over the same 435 ORE ontologies they took 116 from finishing to timing out at
  60 s (`ore_ont_13805` 0.07 → 53.8 CPU-s). Konclude and HermiT agree on 8 probes (each form
  with a control). Two-arm `classify` sweep with the shipped defaults over the 435 ORE
  ontologies with a nominal and an `ABox` assertion (60 s cap): 402 identical, 24 time out and
  8 fail to parse in both arms, 1 budget-truncation difference (`ore_ont_12698`, identical at
  `--pair-timeout-ms 1000`), no outcome changes, CPU flat on a serial recheck.
- **The EL saturator no longer reads `≥n R.X` (n ≥ 2) as `∃R.X` in a definition's
  sufficient direction, a false positive.** With `H ≡ ∃r.(≥2 s.X)` and `Y ⊑ ∃r.∃s.X`,
  `classify` reported `Y ⊑ H` at default settings. Konclude and HermiT both refute it: a `Y`
  whose `r`-successor has one `s`-successor is a countermodel. Reading `≥n` as `∃` is sound
  only where the concept is asserted. Now `≥n R.X` gets its own class (a `MinKey`):
  - it is derived wherever `≥n R.X` is asserted: inside a filler, at top level, or as the head
    of a conjunctive axiom;
  - `MinKey(n,R,C) ⊑ MinKey(m,R,D)` is derived whenever `C ⊑ D` and `n ≥ m`;
  - `MinKey ⊑ ∃R.X` keeps every consequence of the weaker `∃`.

  A definition's `≥2` therefore fires only on a concept entailed to have it. Refusing such
  definitions outright was tried first and lost Konclude-confirmed entailments that depend on
  the same `≥2` on both sides (`SulfonicAcidGroup ⊑ SulfonicAcidDerivativeGroup` on
  `ore_ont_10019`, `1707`, `6333`, `6485`). With the key they are kept. Unflagged, as a
  soundness fix. The false-positive shape does not occur in ORE, so the evidence is 11
  canaries (5 sabotages, each caught) plus the Konclude pair (`≥2` refuted, `≥1` entailed).
- **With `RUSTDL_HARD_GLOBAL_DEADLINE=1`, `rustdl classify` no longer waits on a parse that
  outlasts `--global-timeout-ms` (#162), `RUSTDL_PARSE_DEADLINE`, default ON (`=0` waits).**
  The parser cannot be interrupted, so the command now runs on a worker thread and the main
  thread waits for the parse at most until the deadline. If the parse is still running, it
  prints an empty classification with the new `parse_timed_out` flag set (and every weaker
  cut flag) and exits. Empty is sound; nothing was read. `ore_ont_12898` (a 590 MB file that
  takes ~69 s to parse) at a 1,000 ms budget: 70.2 s → 1.1 s wall, 12.9 GB → 0.4 GB peak
  RSS, same empty answer (before, conversion was cut at once after the parse). When the
  parse fits, output is identical to v0.4.40 on pizza, wine, ro, family, sulo and bibtex.
  Default mode is unchanged. The Python API parses before any budget applies, so it has no
  such flag.
- **A deadline-bounded EL saturation now stops within about one work-queue pop of the deadline
  (#262), `RUSTDL_SAT_WORK_CLOCK`, default ON (`=0` reverts).** It read the clock once every
  4,096 pops, but one pop can insert hundreds of facts. On `ore_ont_15074` the first 4,095
  pops took 14 s, so under a 1,000 ms hard deadline `classify` ran 15–18 s. Subsumer pushes
  and fact inserts now count toward the 4,096 as well: that run takes 1.2 s, and at 3 s and
  8 s budgets wall is 3.2 s and 8.2 s. Over 1,920 ORE ontologies in hard mode
  at 1,000 ms, the slowest run goes from 18.1 s to 2.7 s; no answer differs where both
  versions report themselves complete. Only when a bounded fixpoint stops changes, never
  what it derives.

## [0.4.40] — 2026-10-14

### Changed
- **The static Linux (musl) release binaries use mimalloc (#241).** musl's allocator serialises
  allocation behind a lock, which made rayon-parallel classification ~10x slower than a glibc
  build (#139: PMD core 79–80 s wall and ~935 s of system time, against 5.6–10.3 s with
  mimalloc). Only musl targets get it; glibc, macOS and Windows keep the system allocator.
- **The musllinux Python wheels use mimalloc too (#248).** Same musl allocator lock contention
  as the CLI (#241): `rustdl.classify` on PMD inside `python:3.10-alpine` took 104–110 s wall
  and ~1,000 s of system time with the musl allocator, and 4.9–5.6 s / under 1 s with mimalloc
  (alternated runs, same answers). The extension needs mimalloc's `local_dynamic_tls` feature:
  without it musl refuses the `dlopen` (`import rustdl` fails with "initial-exec TLS resolves
  to dynamic definition"). CI now also builds the CLI for musl, runs it, and checks the musl
  build of `owl-dl-py`, so a mimalloc or `cc` bump no longer first breaks on a release tag.
- **The wedge's nominal (`HF4a` NN) rule looks up the other holder of a nominal through an
  index, `RUSTDL_NN_INDEX`, default ON (`=0` reverts).** When a node gained a nominal `{o}`,
  the rule scanned every node in the graph for another node carrying `{o}`. On an
  ABox-seeded graph, with one node per individual, that scan was about 45% of the classify
  consistency probe on `ore_ont_10073` (~28k nodes). The index returns the same node as the
  scan (same filter, lowest index first), and debug builds check that on every lookup.
  `ore_ont_10073` classify 26.1-27.1 → 16.9-18.5 CPU-s and `ore_ont_10127` 10.0-11.2 →
  7.6-8.5, output identical.
- **The ABox-seeded wedge consistency route is bounded by its deadline instead of a step cap,
  `RUSTDL_SEEDED_FIXPOINT_UNCAPPED`, default ON (`=0` reverts).** The wedge's Horn fixpoint gave
  up after 100,000 steps, so on large ABoxes the classify consistency pre-check stopped well
  before its 3–12 s budget and reported `consistency_undetermined`. Under a deadline it now runs
  until the deadline. The same route serves `is_consistent` (`rustdl consistent`), whose
  wedge attempt can now use its 10 s budget before falling back to the tableau. Measured after
  release on the same 227, `rustdl consistent` with and without the change: 27 → 118 proved
  consistent, 193 → 102 undetermined, 1 inconsistent and 6 past a 180 s cap in both, no answer
  changed; +4.8% wall over the 221 that finished, median per ontology unchanged. Other callers
  keep the cap. Census: 227 ORE ontologies whose
  pre-check was undetermined on an earlier binary. Re-run with and without the change, 100 move
  from undetermined to consistent, 110 stay undetermined, and 17 are decided in both runs.
  Classification output is identical on all 227. Cost: +14.6% wall on that set, almost all of
  it in 41 ontologies that now spend their full budget and still end undetermined. Peak RSS is
  unchanged at the median, at most 1.76×.

### Fixed
- **The wedge's open-rule scans honour the deadline, and a scan the deadline cut short no
  longer concludes `Sat`, `RUSTDL_OPEN_SCAN_DEADLINE`, default ON (`=0` reverts the clock
  reads).** `find_open_disjunction` and `find_open_at_most` visit every node and call
  `is_blocked` on each, which is quadratic in the graph, and never read the clock: on
  `ore_ont_15635`, with a graph of ~247k nodes, one scan ran 177 s past a 3 s budget. They now
  check every 64 nodes. Separately, a deadline that cut a scan short (here, or in the match
  enumeration inside `find_open_disjunction`, which could already happen) could hide an open
  rule, and the frame then concluded `Sat` without having examined the whole graph; it now
  concludes `Stalled`. Both can only turn a verdict into `Stalled`.

- **The rest of the integer/decimal datatype relation (#247), `RUSTDL_DKEY_INT_DECIMAL_CROSS`,
  default ON (`=0` reverts).** #245 related only integer ranges to decimal ranges. Now also:
  integer enumerations inside decimal ranges and enumerations, integers inside decimal
  enumerations, whole-number decimals (`12.0`) inside integer keys, and DISJOINTNESS between an
  integer key and a decimal key whose values do not meet, so `{12} ⊓ ∀p.(xsd:decimal < 0)` is
  unsatisfiable. Each relation is decided on the values; never a blanket integer/decimal
  disjointness, which would be wrong (`xsd:integer ⊂ xsd:decimal`). HermiT agrees on all 29
  adjudication probes. `datatype_value_membership.rs`'s test asserting `"5.0"^^xsd:decimal` is
  not in an integer range pinned one of these misses and is flipped.
- **The wedge fixpoint stops on its deadline when individual events are expensive,
  `RUSTDL_FIXPOINT_ADAPTIVE_STRIDE`, default ON (`=0` reverts).** `horn_fixpoint` read the
  clock every 256 events. On a large ABox graph an event can cost 10-25 ms, so the classify
  consistency probe ran up to ~3 s past its budget: `ore_ont_10073` spent 3.4-3.7 s in the
  wedge route (build + decide) against a 1 s budget in 5 of 6 runs, and 12.5-14.7 s against the
  default 12 s.
  The stride now starts at 1 per search and adapts to the time between clock reads (halve
  past 1 ms, double below 125 µs, at most 256), so `10073` stops at 1.03-1.34 s and
  12.1-12.2 s with identical output. Only when the deadline is noticed changes, never what
  a step derives. On the 424-ontology release corpus: 0 verdict flips, 0 lost, 0 shrunken
  closures; MISSED net ΔMISSED 0, FP 0.
- **`completeness_guaranteed` is now false when an axiom was dropped at conversion (#246).** Its
  contract is "true ⟹ no missed subsumptions", but it never consulted `dropped`, so a pure-EL
  ontology with an unsupported axiom (e.g. `A ⊑ ∃r.(B ⊓ ∀dp.xsd:boolean)`, `∃r.B ⊑ E`)
  reported a guarantee while missing `A ⊑ E`. The engine reasons over the converted KB, which is
  strictly weaker than the input, so the guarantee cannot hold. Affects the
  `completeness_guaranteed` field of `classify --json`, `Classification::completeness_guaranteed()`
  and so `disjoint`'s `incomplete`; `classify`'s `incomplete` stays deadline-only. No answer
  changes.
- **A class axiom dropped for one unsupported conjunct now keeps the conjuncts that convert
  (#180), `RUSTDL_SALVAGE_DROPPED_CONJUNCTS`, default ON (`=0` reverts).** `C ⊑ X ⊓ U` and
  `C ≡ X ⊓ U`, where `U` cannot be converted (e.g. `DataAllValuesFrom(p, xsd:boolean)`), were
  dropped whole, losing `C ⊑ X`. Only the necessary direction is kept: a right-hand side is
  weakened, never a left-hand side, so nothing new can be entailed that the original axiom did
  not entail. The axiom is still counted in `dropped`. `ore_ont_14379` recovers
  `ObservationEvent ⊑ Event` (1 missed → 0). Conversion changes on 6 of the 196 ORE ontologies
  known to drop a class axiom (21 more could not be measured at a 60 s cap); of the 5 of those
  that classify within 60 s, output changes only on `14379`, and the gained pair is in the
  Konclude ∪ HermiT oracle.
- **An `xsd:integer` value or range is now seen to lie in an `xsd:decimal` range (#180),
  `RUSTDL_DKEY_INT_WITHIN_DECIMAL`, default ON (`=0` reverts).** The integer value space is a
  subset of the decimal one, but the two DKey buckets were never related, so
  `∃p.{"12"^^xsd:integer}` was not subsumed by `∃p.(xsd:decimal > 0)`. Conversion now seeds
  `DKey(int) ⊑ DKey(dec)` when every component of the integer set fits inside the decimal range,
  respecting exclusive bounds; an unbounded integer end needs an unbounded decimal end. Enumerations,
  whole-number decimals and integer/decimal disjointness are covered by #247, above.
  `ore_ont_11647` 20 missed → 0. Seeding fires on 25 of
  the 34 ORE ontologies mentioning `decimal`; classify output changes only on `11647`, and all
  20 gained pairs are in the Konclude ∪ HermiT oracle.

## [0.4.39] — 2026-10-13

### Added
- **Told definition matching follows asserted conjuncts transitively (#180),
  `RUSTDL_TOLD_MATCH_CONJUNCT_SUPERS`, default ON (`=0` reverts).** The #139 matcher looked
  for a definition's atomic conjuncts among a class's told superclasses plus ONE hop through
  an atomic conjunct asserted on one of them. Told tables do not split an asserted `⊓`, so a
  conjunct of a conjunct was out of reach: `YeastCell ≡ Fungus ⊓ …`,
  `Fungus ≡ ∃hasInherence.… ⊓ Eukaryote` and `Eukaryote ⊑ Organism` never reached `Organism`, so
  `YeastCell ⊑ UnicellularOrganism ≡ Organism ⊓ …` was left to a tableau probe that did not
  finish inside the full ontology. The candidate's superclasses are now closed over told
  edges and asserted atomic conjuncts, upward only, and a complex conjunct asserted anywhere
  in that closure counts. Each step is a told subsumption or an asserted `B ⊑ … ⊓ C ⊓ …`, so
  every emitted axiom stays entailed.
  - The BakersYeastCell family (`16847`, `12141`, `9024`, `14936`, `12433`) each go from 3
    missed to 0, with no false positives against Konclude ∪ HermiT. `=0` brings the 3 back.
  - A parse-and-convert census of all 1,920 ORE ontologies shows the pass emits more axioms on
    32 of them (31 axioms on 22, 29 on 2, 482 on `6712`, 1 on each of the 5 above). Total
    conversion time is unchanged (5,291 s vs 5,268 s).
  - A two-arm `classify` sweep over those 32 (120 s cap) changes answers only on the 5 targets,
    each gaining exactly its 3 pairs. 26 are identical, 1 times out in both arms, and none
    lost an entailment.

### Fixed
- **The `⊔` look-ahead (`RUSTDL_SAT_LOOKAHEAD`, default OFF) could report a consistent ontology
  as inconsistent.** It seeds the EL saturator with a wedge node's labels, and above the
  named-class range the two engines number classes differently: the wedge's nominal class
  for an individual is the saturator's first synthetic, e.g. the `⊥` key of an `∃r.⊥` filler.
  `a : C`, `C ⊑ D ⊔ E`, `Z ⊑ ∃r.⊥` was reported inconsistent, and so was `wine.ofn` (137
  classes unsatisfiable, 0 subsumptions). Only named class ids are seeded now. A second
  bug under the same flag: a disjunct the look-ahead dropped did not record the deps of the
  labels that killed it, so when every disjunct was dropped the search backjumped past the
  decision responsible and could report a satisfiable class unsatisfiable (7-axiom
  reproducer). Those deps are now folded in, as `RUSTDL_SEMANTIC_BRANCHING` already did.
  Default settings were not affected.

- **A definition's `∀R.B` conjunct is read as implied by its `∃R.B` conjunct when `R` is
  functional (#180), `RUSTDL_FUNCTIONAL_FORALL_DEF`, default ON (`=0` reverts).** The "closure"
  pattern `D ≡ A ⊓ ∃R.B ⊓ ∀R.B` has a sufficient direction the EL saturator cannot read
  because of the `∀`, so a class that is `A ⊓ ∃R.B` was left to a per-pair tableau probe
  that needs over 120 s. With `R` functional (declared, through `InverseFunctional` on its
  inverse, or as a sub-role of either) `∃R.B` already gives `∀R.B`, so conversion now also
  emits `A ⊓ ∃R.B ⊑ D`. `ore_ont_13859` 17 missed → 0 (it reported `incomplete: false`) and
  `ore_ont_7893` 5 → 0, FP 0.

- **The #137 completeness net no longer re-seeds the whole wedge graph at every search frame,
  `RUSTDL_RESEED_AT_LEAF`, default ON (`=0` reverts).** The net (`RUSTDL_RESEED_VERIFY`,
  0.4.29) re-drains the full graph before a fixpoint may conclude `Sat`, catching facts and
  clashes the incremental drain missed. It ran at every frame of the branching search, which
  made label-cache builds 5-7x more expensive on some ontologies: `ore_ont_4903` 17 → 94 CPU-s
  and `ore_ont_8911` 18 → 79 CPU-s between 0.4.28 and 0.4.38, with identical answers. The net now
  always runs where a frame would conclude `Sat`, and at intermediate frames on a back-off: every
  frame after a re-seed finds something (new facts, or a clash on existing ones), doubling the gap
  after each empty one. Same guarantee, since facts only accumulate along a branch. `4903` now
  takes 26 CPU-s and `8911` 29; the nominal-heavy `ore_ont_2182`, `16481` and `6272` go from ~8 to
  ~2.3 CPU-s. On the 424-ontology release corpus: 2 more ontologies classify, 0 verdict flips, 0
  lost, mean wall −12%.

## [0.4.38] — 2026-10-11

### Changed
- **Bump horned-owl 3.0 → 4.0.** API migration only in rustdl: the RDF reader's `read`
  now takes `RDFParserConfiguration` (bridged from `ParserConfiguration` via `.into()`)
  and its `ConcreteRDFOntology` index type must be named (`ConcreteRcRDFOntology`); the OFN
  reader's `read` gained a `Build` generic. No behaviour change in rustdl's own code, but
  4.0's RDF reader is more lenient on non-conformant input that 3.0 aborted on (e.g.
  "unexpected property kind in restriction"), so ontologies that previously failed to parse
  now classify.

### Added
- **Two EL saturator rules that read declared inverses and symmetry (#180), both default ON.**
  The saturator's role hierarchy is named-only, and the wedge reads inverses only with Layer A
  on, which is off above its closure cap. So on `ore_ont_9786` (SIO) 13 entailments that
  Konclude derives were missed. Both rules use the signed role hierarchy, built only when an
  inverse or symmetry axiom exists.
  - `RUSTDL_SAT_INVERSE_FORALL` (`=0` reverts): a told `A ⊑ ∀p.K` becomes the trigger
    `∃s.A ⊑ K` for every named `s ⊑ p⁻`. This is the identity `∀p.K ≡ ¬∃p.¬K` read backwards,
    so it is sound. It recovers `SIO_000022 ⊑ SIO_000004`.
  - `RUSTDL_SAT_INVERSE_FUNC_MERGE` (`=0` reverts): from `X ⊑ ∃p.T`, `T ⊑ ∃s.B`, `p⁻ ⊑ f`,
    `s ⊑ f` and `f` functional (or the inverse of an inverse-functional role), derive `X ⊑ B`.
    The `T`-witness has both `x` and `b` as `f`-successors, so they are equal. It recovers the
    other 12 (six classes, each `⊑ SIO_000003` and `⊑ SIO_999999`).
  `ore_ont_9786` goes from 13 missed to 0, with no false positives against Konclude.
  Two-arm sweep over the 584 ORE ontologies that have an inverse or symmetry axiom plus a `∀` or
  a functional role (one pinned binary, both flags `=0` vs default, 60 s cap). 502 were
  identical, 66 timed out in both arms, and 0 lost an entailment. Answers changed on 10, and
  every flagged row was rechecked serially:
  - 40 pairs gained on 8 ontologies, every one in 3 of 3 runs and in Konclude's closure:
    `9786` (13), the COD family `4469`, `7730` (11 each), `12253`, `3843` (1 each), and the SIO
    variants `12723`, `7532`, `9662` (1 each).
  - `ore_ont_13647` goes from incomplete in 162 s to complete in 53 s, gaining 100 pairs. All
    100 are Konclude-confirmed, and its closure now matches Konclude's exactly.
  - `ore_ont_9654` goes from incomplete in 102 s to complete in 35 s. Konclude cannot load
    it, so there is no oracle. The rules-off arm reaches the same 972-row answer only at
    `--pair-timeout-ms 1000`.
  - `12698` and `4911` were budget noise: the flagged pairs appear in both arms across 3 runs.
  The four one-sided 60 s timeouts all finish in both arms when run serially. Two give
  identical answers (cap noise); the other two are `13647` and `9654` above.
- **Told definition matching (#139), `RUSTDL_TOLD_DEFINITION_MATCH`, default ON (`=0` reverts).**
  A conversion pass that derives `A ⊑ D` when `A` asserts every conjunct of a definition
  `D ≡ X₁ ⊓ … ⊓ Xₙ`, matching complex conjuncts by interned identity (through `A`'s told
  superclasses, to a fixpoint). Sound by construction: every emitted axiom is entailed. Closes
  the last 3 misses on #139's PMD core ontology (`PMD_0010100 ⊑ PMD_0020210` and its two
  superclasses), which needed only `SubClassOf(A, =1 r.P)` against `EquivalentClasses(D, =1 r.P)`
  but were left to a tableau probe that did not finish in 120 s inside the full ontology. That
  ontology now matches HermiT exactly (9,197 pairs, 0 missed, 0 false positives) at the same wall.
  Only definitions with at least one conjunct outside EL are matched; all-EL ones are left to the
  saturator, which derives them anyway. A first version without that filter took five large
  PRO-derived ORE ontologies from ~6 s of conversion to a 120 s timeout. With it, the pass fires on
  63 of 1,920 ORE ontologies; on the rest it walks the axioms once and never builds the told tables.
- **`RUSTDL_HARD_GLOBAL_DEADLINE=1` (default OFF, #162).** By default a global budget that
  parsing and conversion have already used up leaves saturation and preparation unbounded,
  so the run still returns an answer. The flag holds them to the deadline instead (and turns
  off the unbounded empty-closure retry), so the run ends near parse + conversion + budget,
  returning a sound partial answer flagged incomplete, possibly empty. At
  `--global-timeout-ms 1000`: `ore_ont_345` 119.7 s → 18.8 s (parse 14.7 s), `ore_ont_7507`
  99.3 s → 17.3 s, `ore_ont_12128` 62.2 s → 19.3 s.
- **`prep_timed_out` in `classify --json` and Python (#162).** `true` when the global deadline
  cut preparation (EL saturation or building the prepared ontology), so only a partial
  saturation closure is reported and consistency was not fully checked. It can fire at the
  default settings; with `RUSTDL_HARD_GLOBAL_DEADLINE=1` the closure may also be empty. It
  implies `incomplete`; a separate field because it says the whole answer is partial, not that
  some pairs were cut. Python also gains
  `Classification.prep_timed_out` and `Classification.consistency_undetermined`. In Python, a cut
  preparation now produces its own warning; before, it was reported as "1 class pair(s) exceeded
  the timeout".
- **Hard mode now holds conversion to the deadline too (#162), `RUSTDL_CONVERT_DEADLINE`, default
  ON (`=0` reverts; inert without `RUSTDL_HARD_GLOBAL_DEADLINE=1` and a global budget).**
  Conversion polls the deadline: before the component sort, every 1,024 components in the main
  loop, and in the outer loops of the DKey seeding. It skips every later derivation pass once the
  deadline has passed. A cut conversion is a subset of the axioms, so the answer stays sound. It is
  flagged `conversion_timed_out` and `prep_timed_out`, and is incomplete. At
  `--global-timeout-ms 1000` in hard mode: `ore_ont_4141` 102.8 s → 1.9 s, `ore_ont_5368`
  32.3 s → 1.3 s, `ore_ont_16632` 11.1 s → 1.2 s. `ore_ont_12898` 98 s → 74 s, all of it now
  parsing (69 s), which still cannot be interrupted.
- **`conversion_timed_out` in `classify --json` and Python (#162).** `true` when hard mode cut
  conversion, so only part of the ontology was read: axioms past the cut were neither reasoned
  over nor counted in `dropped`, and classes they declare may be missing. It implies
  `prep_timed_out` and `incomplete`, and is never set in the default mode. Python gains
  `Classification.conversion_timed_out`, and a cut conversion gets its own warning instead of
  the preparation one, matching the CLI.

### Fixed
- **An enumerated class now inherits a superclass its members share only through told
  subsumption (#180), `RUSTDL_ONEOF_TOLD_CLOSURE`, default ON (`=0` reverts).** For
  `X ≡ {a₁ … aₙ}`, the saturator seeds `X ⊑ C` for each `C` every member belongs to, but it
  compared only the members' ASSERTED types. `ore_ont_6822` types its eight
  `EducationOrdering` members with eight different leaves, all `⊑ … ⊑ Education`, so the
  intersection was empty and `EducationOrdering ⊑ Education` (and two more pairs) were missed
  with `incomplete: false`. The rule now closes each member's asserted types under the told
  atomic subsumptions first. Sound: a told superclass of an asserted type is a type of the
  member.
- **The EL saturator's role hierarchy now follows declared inverses and symmetry (#180),
  `RUSTDL_SAT_SIGNED_ROLE_SUPER`, default ON (`=0` reverts).** Its role closure was named-only,
  so `hasMember ⊑ hasElt` with `memberOf ≡ hasMember⁻` and `eltOf ≡ hasElt⁻` never gave
  `memberOf ⊑ eltOf`, and a domain on `eltOf` never reached `memberOf`'s sources. The pair was
  left to the wedge, which reads inverses only with Layer A on, and Layer A is off above its
  closure cap. The closure now runs over signed roles (each source is a logical identity, so
  this is sound) and keeps the inclusions between named roles. Recovers `JewishPerson ⊑ Group`
  and `Rabbi ⊑ Group` on both COSMO variants `ore_ont_16420` and `ore_ont_9577` (Konclude
  confirms; FP 0).
- **`--global-timeout-ms` now bounds the classify inconsistency pre-check (#162, partial).**
  Its `ABox`-saturation and wedge routes ran against their own adaptive budget (up to 12 s)
  whatever the global budget said: `ore_ont_1043` at 500 ms spent 12.9 s there (18.2 s total,
  now 5.5 s, identical rows). Each route now stops at the earlier of its own budget and the
  global deadline, and is skipped once that has passed. A skipped or cut route is reported as
  `consistency_undetermined` unless the wedge reached a model. Parse and conversion are still
  not interruptible, so #162 stays open for that half.
- **The Protégé plugin logs `wedge_hierarchy_blind`** as its own warning (#225).

## [0.4.37] — 2026-10-10

All of these are correctness or completeness-signal fixes. Each behaviour change
has its own default-ON flag (`=0` reverts it). None changes an answer on the
curated corpus, and each was swept on ORE with every difference checked against
Konclude: 0 false positives.

### Fixed — a probe helper id could alias a nominal class (#205)

The per-pair wedge probe picked its helper class ids from just past the named
classes, but ids past them are reserved for nominal classes, and
`DifferentIndividuals(a, b)` adds `{a} ⊓ {b} → ⊥` afterwards. The helper could
alias `{a}` and its complement `{b}`, giving a spurious clash and a **false
positive** subsumption. At default settings the label heuristic masked it; with
`RUSTDL_LABEL_HEURISTIC=0` three ORE ontologies carried 405–1225 false pairs
each. Fixed unconditionally.

### Fixed — the wedge never generated an inverse-role `≥n` (#190, #206)

A plain `A ⊑ ≥2 q.D` with `q` declared the inverse of `p` fired once, generated
nothing, and the wedge trusted the resulting `Sat`. So `A ⊑ ≥2 q.D ⊓ ≤1 q.D`
came back satisfiable, reported complete. Inverse `≥n` now generates
successors the same way `∃R⁻` does.

### Fixed — `InverseFunctional(p)` was missed through declared inverses and sub-roles (#207, #208, #209, #210)

The derived `≤1 p⁻` was only emitted when the `≥2` generator was written on
`p⁻` itself. A `≥2` on a role that equals or is below `p⁻` is now recognised,
whether through `InverseObjectProperties`, `SymmetricObjectProperty`,
`EquivalentObjectProperties`, sub-roles, or chains of these. The narrower
`∃`-generator widening, which would bring back known 19–47× slowdowns, is
still deliberately not done.

### Fixed — per-query `sat` and Layer-A-off `classify` missed sub-role `≤1` clashes (#211, #212)

- The main tableau's role matching now consults the signed role closure
  (`RUSTDL_TABLEAU_SIGNED_ROLES`). This fixes `sat` / `is_class_satisfiable`
  and classify with the wedge off.
- Conversion now emits the entailed `∃s.⊤ ⊑ ≤1 s` for a `≥2`-bearing
  sub-role `s` of a `≤1`-bound role (`RUSTDL_SUB_ROLE_FUNCTIONAL_MAX`). This
  fixes classify without Layer A.

### Fixed — `∀` over a transitive role (and general role chains) missed in the main tableau (#213, #215, #216, #217)

- The role-chain rule only looked forward from a chain's head, so an edge
  completing a chain further down was never composed. `Transitive(r)` with
  `A ⊑ ∃r.∃r.¬D ⊓ ∀r.D` came back satisfiable, reported complete. The rule now
  also fires from the chain's middle (`RUSTDL_TABLEAU_CHAIN_MIDDLE`).
- Chain legs now also consult the signed role closure. This catches, for
  example, a sub-role of a declared inverse.

### Fixed — a timed-out class satisfiability check was reported complete (#218, #219)

When classify's per-class satisfiability check was cut (by deadline, by a
search give-up, or by the node cap on the unbounded path), the class was kept
as satisfiable with nothing recorded. It is now recorded as an undecided
`(c, c)` pair, so `incomplete` is set (`RUSTDL_UNSAT_PROBE_CUT_INCOMPLETE`).

### Added — `wedge_hierarchy_blind` (#214, #220, #221)

`classify --json` has a new field `wedge_hierarchy_blind`, with a matching
Python getter `Classification.wedge_hierarchy_blind`. It is `true` when the
wedge ran without its role-hierarchy matching over a non-trivial role
hierarchy. That happens when Layer A is off, either by
`RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` or because the role closure exceeded
`RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE`.

When the field is set:
- entailments needing sub-role, inverse or symmetric reasoning may be missing;
- `completeness_guaranteed` is false;
- the CLI and Python emit a warning.

It deliberately does **not** set `incomplete`, which still means only "a
deadline fired" (`RUSTDL_REPORT_WEDGE_HIERARCHY_BLIND`).

### Fixed — wedge-off classify never tested same-tier primitive super-classes (#192, #222)

With the wedge off there are no labels, so the same-tier sweep had no
candidates. A subsumption between two classes in the same tier whose
super-class is primitive was therefore never tested. #192's example is
`Reflexive(r)` + `Functional(r)` + `A ⊑ ∃r.B`, which missed `A ⊑ B`.

The main tableau's per-class model labels now nominate candidates, and each one
is still verified before it is reported (`RUSTDL_CLASSIFY_TABLEAU_LABELS`).

## [0.4.36] — 2026-10-05

### Fixed — a reflexive role's contradiction was not read as an inconsistency (#194, #197)

Contracting a reflexive role's atoms (#191) can turn a role axiom into an
empty clause: `Reflexive(r)` + `Asymmetric(r)`, `Reflexive(r)` +
`Irreflexive(r)`, a reflexive role under an asymmetric super-role, or two
disjoint reflexive roles. Such a KB is inconsistent, but `classify` and
`consistent` reported it consistent. An empty clause from the clausifier is
now read as an inconsistency on the classify pre-check and on both the
bounded and unbounded `is_consistent` paths. It is gated on a
`ReflexiveObjectProperty` being present, and every emitted clause is
entailed, so this cannot report a consistent KB inconsistent.

### Fixed — `DisjointObjectProperties` was not enforced by the wedge (#198, #199)

The clausifier dropped `DisjointObjectProperties`, so a node with the same
successor under two disjoint roles did not clash in the wedge. It now emits
`R(x,y) ∧ S(x,y) → ⊥` for each pair. A repeated operand (`Disjoint(r, r)`)
is skipped: OWL 2 reads the operands as a set, so the axiom says nothing,
and the clause would have emptied `r`.

### Fixed — the main tableau's asymmetry and role-disjointness checks ignored the hierarchy (#198, #200)

`apply_role_axioms` compared raw role ids on out-edges only, so an
asymmetric or disjoint role was not enforced through its sub-roles, its
declared inverses, symmetric roles, or incoming edges. It now matches edges
the way `∀`/`∃` do. This affects `sat`, `subclass`, `explain` and `realize`.

Review found that the stronger check exposed a false positive in the `≤n`
merge step (#76): the trial merge kept the first candidate pair whose merged
node had no label clash, even if that merge broke asymmetry by fusing an
edge with its reverse, so a satisfiable class could come back unsatisfiable
on the per-pair surface. One form of this was already present on `main`. A
trial merge is now also rejected when it violates a role axiom at the parent
or the survivor. `classify` was not affected.

Still open: a symmetric sub-role of an asymmetric role is not caught (a miss,
not a false positive), and a merge whose clash appears only later is still
committed without a choice point (the #76 limit).

## [0.4.35] — 2026-10-05

### Fixed — a disjunction on a merged ghost node never closed (#139, #189)

After a `≤1` merge folds node *g* into survivor *s*, the wedge wrote a chosen
disjunct onto *s* but checked it on *g*, so the disjunction was re-picked until
the depth cap and a satisfiable class came back `Stalled`. A disjunct now counts
as satisfied on the raw node **or** its representative. This only removes branch
points, so it is FP-safe. No flag. On #139's PMD ontology: 350 → 0 label-cache
no-verdict classes, user CPU 973 → 61 s, MISSED vs HermiT 23 → 3, FP 0. It also
explains the #182 wedge give-up.

### Fixed — a met `≥n` disjunct was never counted as satisfied (#190, #191)

`generate_at_least` declines when *n* distinct qualified successors already
exist, but `head_atom_satisfied` never counted `≥n`. So a chosen `≥n` disjunct
could be a no-op that left its clause open, re-picked to the depth cap. It now
counts as satisfied under the same guard, inverse roles counting predecessors.
This only removes branch points, so it is FP-safe. Two-arm sweep over the 497
cardinality-bearing ORE ontologies: **15 recovered, 0 lost**, wall −24% where
both arms finish (e.g. `ore_ont_10460` 88 → 0.5 s, `ore_ont_14272` 175 → 0.8 s).
All five members of the `--pair-timeout-ms 1`-sensitive set recorded in
CLAUDE.md recover.

### Fixed — role characteristics were silently dropped from the wedge (#191, #192, #193)

`ReflexiveObjectProperty`, `IrreflexiveObjectProperty` and
`AsymmetricObjectProperty` fell into the clausifier's catch-all without being
counted as deferred, so the wedge never enforced them and `classify` could miss
entailments while reporting `incomplete: false`. Example: `Reflexive(r)` +
`Range(r, C)` entails `⊤ ⊑ C`.
- **Reflexivity** is applied by contracting each reflexive role atom in a clause
  body. It is closed upward over `SubObjectPropertyOf` and
  `EquivalentObjectProperties`.
- **Irreflexivity** becomes `R(X,X) → ⊥`, and **asymmetry** becomes
  `R(X,y) ∧ R(y,X) → ⊥`.

These add only entailed clauses: 0 FP over 85 adversarial probes against
Konclude ∪ HermiT and over the corpus checks.
- **Reflexive (38 ORE ontologies):** 0 lost; `ore_ont_10517` recovered (DNF →
  ~9 s, FP 0 vs Konclude).
- **Four completeness gains** where the old answer claimed complete on three of
  them: `ore_ont_13584` MISSED 135 → 2, `13700` 2 → 0, `2548` 2 → 0, `9786`
  55 → 15.
- **Irreflexive / Asymmetric (20 ORE ontologies):** corpus-inert, 13 identical
  answers and 7 both at the cap.

Known residuals are tracked in #192 (reflexive + `Functional`/`≤n`) and #194.

### Fixed — a consistency give-up re-checks the ABox by connected components (#182)

When the full-effort consistency check still gives up, the ABox is partitioned
into connected components of individuals (linked by property assertions,
`SameIndividual`, `DifferentIndividuals`), packed smallest-first into batches of
at most 64 ABox axioms, and each batch is checked against the full TBox/RBox
under its own deadline. A batch with no model proves the whole ontology has
none (monotonicity), so `inconsistent` is reported; a consistent or undecided
batch proves nothing and the answer stays `unknown`. Inconsistency direction
only, so FP-safe by construction. `RUSTDL_CONSISTENCY_COMPONENTS=0` reverts;
`RUSTDL_CONSISTENCY_COMPONENT_BATCH{,_MS}` and `RUSTDL_CONSISTENCY_COMPONENTS_MS`
(default 60 s total) tune it.

The full ECO+GENEPIO merge from #182 goes `unknown` → **`inconsistent`** in
~38 s (the clash sits in a 42-axiom component; Konclude agrees). Batch size
matters: at 256 the clash component lands in a 701-axiom batch that also gives up.

**Corpus effect is zero, and the cost is stated.** Each batch re-prepares the
whole TBox, so a feasibility gate skips the retry when the batches cannot all be
prepared within the budget. Over 1,920 ORE ontologies: 251 `unknown`; the gate
skips 136 (+0.6 s each), 27 have no ABox, and 88 run the retry, recover
**none**, and pay **+27.8 s** each on average. A pre-change control over all 251
unknowns plus the 81 timeouts/OOMs is result-identical (0 verdict changes, 0 new
timeouts).

## [0.4.34] — 2026-10-03

### Changed — `consistent` decides at full effort, and says `unknown` when it still gives up (#182, #185)

⚠️ **Visible CLI behaviour change.** When the engine gives up on a consistency
check — the bounded tableau fall-through hitting `RUSTDL_CONSISTENCY_FALLBACK_MS`,
or the node cap on the no-ABox path — `rustdl consistent` now prints **`unknown`**
with an explanation on stderr and **exits 3** (the `verify-el` Unresolved
convention). `--json` gains `"incomplete": true` and also exits 3; the verdict field
is kept. Previously a give-up printed a plain `consistent` with exit 0: a sound
under-approximation the caller could not see. Scripts that treat exit 0 +
`consistent` as a verdict will now see `unknown` on those inputs; raise
`RUSTDL_CONSISTENCY_FALLBACK_MS` to turn them back into real verdicts.
`QueryStats` gains `incomplete` for library callers.

**Full effort** (`RUSTDL_CONSISTENCY_FULL_EFFORT`, default ON, `=0` reverts): the
fall-through probe now runs with early-abandon suppressed. Early abandon was tuned
for per-pair classify probes, where a give-up costs one pair; on `is_consistent` it
costs the verdict. The #182 reproducer (97 axioms, from an ECO + GENEPIO merge;
HermiT, Konclude and JFact all say inconsistent) flipped to `consistent` at ~124
ABox individuals purely on the abandon threshold. It now answers `inconsistent` at
the default in ~2.5 s.

Measured over all 1,920 ORE ontologies, two arms: **248 (13%) go `consistent` →
`unknown`** with identical walls — those answers were deadline give-ups all along —
0 `consistent` → `inconsistent`, 1,516 unchanged at +0.87% aggregate wall.

Still open in #182: the full ECO + GENEPIO merge, where no budget suffices (HermiT
finds the clash in ~8 s). It now reports `unknown` rather than `consistent`.

## [0.4.33] — 2026-10-01

### Fixed — an unrepresentable RHS existential body no longer drops the whole fact (#180, #183)

`X ⊑ ∃R.body` entails `X ⊑ ∃R.⊤` for EVERY body, but a body the EL lowering
could not represent (a union filler, in COSMO) dropped the whole existential
fact, so `DomainSub` — which already walks `role_super` — had nothing to fire
on and `Domain(S)` for told supers `S ⊒ R` was silently missed. The lowering
now weakens such a body to the per-role ⊤-witness the `∃R.⊤` arm already uses.
Sound in the one-directional fact position only, and scoped to exactly the two
Atomic-LHS sites that push such a fact; the And-LHS arm (whose two-way marker
would make the weakening unsound) still drops, pinned saturation-only with the
wedge covering it end-to-end. A provably-⊥ filler keeps its emptiness.
Measured: `ore_ont_16420` MISSED **130 → 2**, `ore_ont_9577` **82 → 2**
(serially stable), with the pairs answered by saturation instead of per-pair
tableau probes — dissolving #180's tier-walk-economics problem for this class.
610-oracle paired sweep: 602 identical, zero regressions (every flagged row
dissolved under serial adjudication), FP=0 in both arms everywhere.

Post-release ORE residual: **~148 missed entailments over 15 ontologies**
(4,284 when #160 opened).

## [0.4.32] — 2026-09-30

### Added — signed role hierarchy: polarity-crossing inclusions reach the matcher (#177, #178)

`RoleHierarchy` was keyed on polarity-blind `RoleId`, so an inclusion that crosses
polarity — `supersetOf ⊑ setRelation` where canonicalisation rewrites `supersetOf`
to `subsetOf⁻` — was structurally unrepresentable, and every entailment riding on
it was silently missed. A SIGNED closure over `Role` (index `2·id + polarity`) now
records `SubObjectPropertyOf` as asserted AND in canonical spelling,
`InverseObjectProperties(a,b)` as the four `a ≡ b⁻` inclusions, and symmetry as
`p ≡ p⁻`, with every edge carrying its logical mirror (`R ⊑ S ⟹ R⁻ ⊑ S⁻`);
`role_matches` and the trigger widening consult the signed closure, and the
id-space `add_sub_role` seeds it too so no builder client can construct a narrower
signed view. 610-oracle paired sweep: **112 ontologies gain 2,652 previously
missed entailments — ~84% of the residual ORE missed mass — with FP=0 in both
arms, zero rows worse, zero answer changes elsewhere**; the SWEET family closes
outright. One documented wall regression (`ore_ont_9429`, complete → timeout,
reproduced serially; `RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` restores baseline).
As a side effect, three routes of the inverse-pair-functionality known limitation
(`Functional(R)` + `Inverse(R,S)`, including the two-link chain and the
`ore_ont_4141` 7-axiom core) are now decided inconsistent at the DEFAULT —
`RUSTDL_INVERSE_PAIR_FUNC` remains for the reverse
(`InverseFunctional(R) ⟹ Functional(S)`) direction only.

### Changed — `layer_a_affordable` gauges the SIGNED closure; cap 128 → 144 (#178, #179, #160)

The Layer A affordability guard now measures the signed max closure — the quantity
the matcher actually walks — after an id-space cap raise admitted galen (id-max 85,
signed-max **826**: its inverse structure fuses all 413 roles into one signed
component) into a >3,500 CPU-s DNF that the soundness net caught. Census over the
530 measured ORE oracles: no pre-#177 admission exceeds signed 128, so nothing the
shipped release admits is declined. The default cap then moved 128 → 144 on a
measured gap: `ore_ont_9151` (COSMO, signed 138) recovers **all 143** of its missed
entailments for +9 s wall, and a two-arm sweep over the entire (128,144] band — the
provable blast radius, 11 ontologies — shows the other ten byte-identical with flat
walls. The boundary stays below 148 deliberately: `ore_ont_16420`/`9577` (156) go
48 s → DNF on admission and `ore_ont_9786` (382) trades 13 pairs for 87× wall
(now tracked as #180). `RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE` overrides.

Post-release ORE residual: **356 missed entailments over 17 ontologies** (from
4,284 when #160 opened), FP=0 corpus-wide throughout.

## [0.4.31] — 2026-09-25

### Changed — `classify` compares same-tier classes by default (#160 Gap 1, #169)

The tier walk groups classes by closure-subsumer count and never compares same-tier
members, silently missing engine-derivable subsumptions — the largest single slice of
the ORE missed-entailment profile. `RUSTDL_CLASSIFY_SAME_TIER` (previously an opt-in
priced at ~2× wall) was first INVERTED — the old implementation unioned every
label-set member into the defined-sup sweep, enumerating O(|sups|×n) candidate pairs
(62M pruned on one ontology) and giving every NoVerdict candidate a budget-burning
probe against every sup, which took 27 of 610 ORE ontologies from complete to DNF.
Every measured recovery is a label PASS-THROUGH pair, so the pass now generates
exactly those pairs. Then the default flipped on the re-sweep: **+745 entailments,
FP=0, zero real regressions** (all timeout flips symmetric and serially dissolved),
flagship sweep-phase cost down 28×. `RUSTDL_CLASSIFY_SAME_TIER=0` reverts.
The flip also closed #114's pinned sibling gap as a side effect, and
`classify_role_hierarchy_enabled` lost its `|| same_tier` clause so
`RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` (the #139 escape hatch) keeps working.

### Fixed — composed-chain ranges are no longer certified saturator-complete (#108, #168)

`t∘u ⊑ r`, `r∘v ⊑ s`, `Range(s,F)`: the #84 range fold keys on DECLARED pairs and
never forms the composed key, so the entailment was missing while the gate certified
the closure complete (the D10 shape). Probing showed the tableau proves every
composed shape, so the fix is a certificate correction: `has_composed_chain_range`
de-certifies exactly the incomplete condition (cross-chain composition with an
EFFECTIVE range on the outer super — 2.2% of the ORE pool, vs 16% for naive
"any composition", which would have cost `ro` its fast path). 34 oracle-backed
de-certified ontologies: answer-identical, FP=0.

### Fixed — the wedge wakes positive first-leg clauses at inverse-edge targets (#135, #170)

`src —r⁻→ tgt` asserts `r(tgt, src)`, but nothing woke a positive first-leg clause
(e.g. a chain `r∘p ⊑ p`) at `tgt`, so `classify` silently missed pairs `subclass`
proves. The canon and the matcher were already correct — the gap was TRIGGERING, the
mirror of SP1's inverse-first-leg case. New `pos_first_target_trigger` table,
dispatched only for inverse-polarity edges (free on ontologies without them).
Corpus: +76 confirmed entailments (one +39 serially confirmed), FP=0, zero losses.

### Fixed — `InverseFunctionalObjectProperty` works without an ABox (#149, #171)

Both spellings were inert on ABox-free ontologies (wrong `satisfiable` with empty
`dropped`). `InverseFunctional(p⁻)` is now normalized to `FunctionalRole(p)` at
conversion (an exact identity), and the `≤1 r⁻` GCI's ABox-only admission gate
gained the TBox-aware predicate its own doc asked for: admit where the TBox can
put two `r⁻`-successors on one node. The three ontologies whose 19–47× regression
created the gate stay excluded (verified per-role before the predicate was
written); corpus answer-neutral, FP=0.

### Changed — `RUSTDL_BOUND_STALL_TAIL` is adaptive (#139, #172)

The blanket skip forfeited every fallthrough rescue; the rescue rate is
ontology-dependent by two orders of magnitude (~0/71,598 on the #139 reporter's
ontology vs 98/16,781 on `ore_ont_8273`). The flag now pays by observed rescue rate
(64-fallthrough sample, 1/512 floor, 1-in-32 probes below it — the floor retuned
once from 1/256 after load-truncation dipped the marginal payer under it). Measured:
reporter CPU **−55/−61%** (vs blanket's −48%), `8273` keeps all rescues the blanket
forfeited, five DNFs still rescued, 600/610 identical, FP=0. Still default OFF.

### Fixed — the `--global-timeout-ms` dead zone (#162, #173)

A mid-range budget returned ZERO rows while smaller and larger budgets returned the
complete answer: bounded prep aborted saturation and read off a closure with nothing
reportable. An aborted saturation whose closure yields nothing (reported→reported
edges or a reported unsat — the first predicate counted synthetic Tseitin subsumers
and never fired) is now retried unbounded, observably (`prep_empty_retry` + banner).
Verified statistically on the live wandering zone: base 6 zeros/20 reps; fixed
0 zeros/40 reps with 19 banner-proven rescues. The wall-bounding half of #162
remains open.

Cumulative ORE effect of 0.4.29–0.4.31: missed entailments 4,284 → ~3,165 (−26%),
FP=0 throughout.

## [0.4.30] — 2026-09-21

### Fixed — crates.io publish was broken by #126, caught by 0.4.29's tag preflight

`v0.4.29`'s `Publish crates` preflight failed: `owl-dl-cli` depends on `owl-dl-verify`,
which was `publish = false`. The combination is new — at 0.4.28 `owl-dl-cli` was itself
`publish = false` (fork `[patch]` reasons), so preflight never examined its dependencies;
#126 flipped the cli back to publishable without revisiting the verify crate, and the
preflight only runs on tags, so 0.4.29 was the first to see it. `owl-dl-verify` is now
published, with its long-standing caveat moved into the crate description: a `Violated`
verdict is a diagnostic lead requiring adjudication, not a proof of unsoundness.

`v0.4.29` remains a valid release for CLI binaries and Python wheels; its crates were
never published, so crates.io goes 0.4.28 → 0.4.30.

## [0.4.29] — 2026-09-18

### Added — `RUSTDL_BOUND_STALL_TAIL` (opt-in, default OFF), and honest INCOMPLETE captions (#139)

**Erratum: this entry was missing from the release cut.** The release branch was created
from the #139 working branch rather than `main`, so this shipped in 0.4.29 while the
release PR claimed it did not. Recorded here rather than silently backfilled.

What shipped, all default-off or behaviour-neutral:

* `RUSTDL_BOUND_STALL_TAIL=1` skips the main-tableau fallthrough after a wedge **stall**
  (the existing `RUSTDL_BOUND_DIVERGED_TAIL` covers only formal divergence). Measured on
  the #139 reporter's ontology: CPU 13 738 → 7 147 s (−48 %) for 19 of 9 123 closure
  entailments (0.21 %) — and those 19 are exactly the fallthrough's only rescues, so this
  is a real completeness trade, opt-in until a corpus MISSED sweep sizes it.
* `HyperVerdict::NoWedge` split out of `Unknown`, so "the wedge stalled" and "there is no
  wedge" are distinct — without this, `RUSTDL_HYPERTABLEAU=0` plus the flag would have
  silently skipped per-pair reasoning entirely. Neutral when the flag is off.
* The INCOMPLETE banner now distinguishes budget-exhausted pairs from policy-skipped ones,
  and its re-run advice names the env vars that must be cleared — previously it told users
  an unbounded re-run would be complete, which is false under a tail bound.
* `stall_tail_skips` / `diverged_tail_skips` are now merged from worker stats and printed
  (`# tail-bound skips:`), so the skip is observable.

### Changed — `classify` uses the role hierarchy by default (`RUSTDL_CLASSIFY_ROLE_HIERARCHY`, now ON) (#128, #163)

The hypertableau's `role_matches` can now traverse symmetric edges backwards and accept
sub-role edges during default `classify` — previously this required an opt-in flag, so
default `classify` silently missed entailments that `rustdl subclass` proved on the same
binary (the #128 report: `DiscomfortT1a ≡ DiscomfortT1b` was absent from `classify` output).

Measured on the 610-ontology ORE pool (Konclude oracles, paired arms):
**+294 entailments recovered, 0 new false positives, 0 answer regressions.** CPU-time cost
(wall is not measurable on the benchmark host — see `docs/benchmarks/2026-09-18-…`):
median **1.00×**, p90 1.32×, p99 2.43×, max 6.3×; 13 of 418 rated ontologies above 1.5×;
**3 of 544 pushed past a 600 s cap** (`ore_ont_16372`, `ore_ont_9890`, `ore_ont_14551`),
plus one field report of +51% CPU (#139). No structural predicate separates that tail —
three candidate gates were fitted and refuted on held-out data — so the escape hatch is
the flag itself: **`RUSTDL_CLASSIFY_ROLE_HIERARCHY=0` restores the previous behaviour.**

A guard keeps the flip affordable where it is provably not: when any role's sub/super-role
closure exceeds `RUSTDL_CLASSIFY_ROLE_HIERARCHY_MAX_CLOSURE` (default 32), Layer A stays
off and behaviour is exactly the old default. This exists for deep role ladders — the
in-repo 300-deep fixture went from 105 s to not finishing in 3600 s without it.

### Fixed — a sub-role edge never woke a super-role-body clause in the wedge (#128, #159)

`index_one_clause` filed a Horn clause under its body atom's own role, while `Event::Edge`
dispatch looks up the edge's role — so an `R`-edge never woke a clause whose body wants
super-role `S`, even though `role_matches` (hierarchy threaded) accepts that edge. Same gap
one indirection away in `inverse_first_trigger` (the shape `ObjectPropertyRange` takes at
the far endpoint). Both trigger tables are now widened by sub-roles at index build.
Validated against the full ORE pool: 0 attributable answer changes; mutation-checked tests.

### Fixed — `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS` was inert for exactly the pairs that needed it (#160, #161)

Issue #66's remedy (withdraw trust in a wedge `Sat` out of fragment) lives inside
`subsumes_via_tableau`, but the Phase 7 label heuristic pruned `sup ∉ labels` pairs one
layer above it, so the flag changed nothing alone. The prune is now gated the same way:
out of fragment with the flag on, a prune falls through to verification.
`ore_ont_3258`: MISSED 200 → 0, closure exactly matching the oracle. Still default OFF —
blanket verification does not scale on prune-heavy ontologies.

### Fixed — the wedge branch recursion now grows its stack on demand (#147, #155)

Supersedes the fixed-size rayon pool stack below: `stacker::maybe_grow` (512 KiB red zone,
8 MiB heap segments) around `solve`, so the bound is heap capacity rather than a guessed
constant. 0 aborts at a forced 2 MiB stack — the size that previously aborted reliably.

### Added — head-present skip in the Horn fire loop (#128, #157)

`fire_clause` skips the whole body match when the clause's single head atom is
`Class(c, X)` and the node already carries `c` — an identity under `HyperNode::add`'s
keep-first rule, not a heuristic. Removes 21–23 % of all `fire_clause` calls; wine and
galen ~8 % faster, no fixture regressed. `RUSTDL_HEAD_PRESENT_SKIP=0` reverts.

### Changed — horned-owl 1.4 → 3.0; fork dropped; whelk-compare retired (#99, #123, #126)

Known regression recorded in `CLAUDE.md`: 7 ORE ontologies that parsed under 1.4 fail to
parse under 3.0 (#136 tracks).

### Fixed — saturation lowering gaps for Domain/Range and datatype buckets (#110–#129)

A batch of pre-#128 correctness fixes: inverse-role `ObjectPropertyDomain/Range` lowering
(#125/#129), XSD integer-derived types' DKey bucket (#121/#127), partial Domain/Range
filler decomposition with provenance mirrors (#118–#120), non-atomic GCI domain heads
(#114/#116), unions of enumerations in data cardinality positions (#42/#115), conjunctive
domain/range fillers (#110/#112), and the ⊤-floor scoped to marker-only labels (#103/#109).


### Fixed — `RUSTDL_SEMANTIC_BRANCHING=1` aborted with a worker stack overflow (#147)

`classify` died with `fatal runtime error: stack overflow` (rc=134, core dumped) in a rayon
worker on `ore_ont_9890`. An abort is a bad failure mode for a reasoner: no partial result,
no `ReasonError`, and nothing the caller can catch.

**Bounded recursion, not runaway.** The wedge's `solve` recursion is depth-capped
(`HYPER_WEDGE_DEPTH = 256`, deepening to 512 via `HYPER_WEDGE_DEPTH_SCHEDULE`), so the
stack requirement is bounded at roughly `depth × frame`. It simply exceeds rayon's default
worker stack, and rustdl never configured the pool.

Bisected — and the requirement scales with **configuration**, not only with the ontology:

| configuration | aborts at | completes at |
| --- | --- | --- |
| `SEMANTIC_BRANCHING=1` | 4 MiB | **8 MiB** |
| `SEMANTIC_BRANCHING=1` + `CLASSIFY_ROLE_HIERARCHY=1` | 16 MiB | **32 MiB** |

The second row is why the first measurement alone was not enough: the role hierarchy makes
`role_matches` admit more candidates, deepening the branch search *within the same depth
cap*. A 16 MiB default would have left the combination still aborting.

`ensure_rayon_pool()` now installs the global pool at **32 MiB** per worker, covering both
measured points. Idempotent and best-effort: `build_global` fails when a pool already
exists, which is the right outcome when an embedding application configured its own — we
do not override someone else's choice. `RUSTDL_RAYON_STACK_MB` overrides, and forcing it
to `2` reproduces the original abort exactly, which is the control for both the mechanism
and the knob. Thread stacks are reserved lazily on Linux, so an unused reservation costs
address space rather than RSS.

**Negative result worth recording.** This crash was blocking an avenue on #128: semantic
branching's prune looked like the right shape for that issue's remaining blocker, a branch
storm on `ore_ont_9890` (⊔ branches 126k → 543k under the role hierarchy). Now that it
runs, it does **not** help — `ROLE_HIERARCHY=1` alone is 42.6 s, with `SEMANTIC_BRANCHING=1`
45.6 s, same 645 rows. That avenue is closed, which is only knowable because the abort is
gone.

### Fixed — `InverseObjectProperties` was read without its polarity, a latent FP source (#145)

The axiom asserts `a ≡ b⁻`. Two consumers compared role ids and discarded polarity —
`collect_inverse_pairs` (which feeds the tableau's `declare_inverse_pair`) and the
`mark_symmetric` arm of `build_role_hierarchy`:

| axiom | actually asserts | old reading |
| --- | --- | --- |
| `InverseObjectProperties(p, p)` | `p ≡ p⁻` — symmetric | symmetric ✔ |
| `InverseObjectProperties(p, ObjectInverseOf(p))` | `p ≡ (p⁻)⁻` — **tautology** | symmetric ✘ |
| `InverseObjectProperties(p, ObjectInverseOf(q))` | `p ≡ q` — role **equivalence** | `p ≡ q⁻` ✘ |

Row two invents a symmetry nobody declared — a false-POSITIVE source, and a widening
one since #133 taught `role_matches` to walk chain legs backwards on a symmetry record.
Both sites now require MATCHING polarity. Dropping the mixed case is an
under-approximation (a role equivalence goes unrecorded) and therefore sound; recording
a relationship the axiom does not assert is not.

**Unreachable today, and that is the point.** horned-owl rejects `ObjectInverseOf` inside
`InverseObjectProperties`, while Konclude and HermiT both accept it — so the protection
was an accident of a dependency, not a property of this code. The horned-owl 1.4 → 3.0
upgrade (#126) could have turned the hazard live with nobody touching the reasoner;
verified that it did not, but the next bump might.

`crates/owl-dl-reasoner/tests/inverse_polarity_guards.rs` therefore pins the parser
behaviour as the *stated reason* we are safe, with instructions for what to do when it
flips — check the guards, then replace the tripwire with the real behavioural
assertions — rather than letting the protection disappear unnoticed. Two controls come
with it: a named self-inverse pair must still be symmetry, and a distinct named inverse
pair must still be an inverse pair, so the tightening cannot silently over-reject.

### Fixed — `SymmetricObjectProperty(ObjectInverseOf(:p))` was silently ignored (#144)

A role is symmetric iff its inverse is, so `SymmetricObjectProperty(ObjectInverseOf(:p))`
and `SymmetricObjectProperty(:p)` are semantically interchangeable. rustdl acted on the
named spelling and **silently dropped** the inverse one — empty `dropped`, no warning,
just a missing entailment. One syntactic change, two different answers:

| spelling | `A ≡ B` derived? |
| --- | --- |
| `SymmetricObjectProperty(:p)` | **yes** |
| `SymmetricObjectProperty(ObjectInverseOf(:p))` | **no** |

(on `Symmetric(p)` + `p ∘ q ⊑ q` with `A ≡ ∃p.Y ⊓ ∃q.Z`, `B ≡ ∃p.(Y ⊓ ∃q.Z)`; HermiT
derives the equivalence for both spellings).

Two `!role.is_inverse()` guards were responsible — in `expand_role_characteristics`, which
lowers `SymmetricRole` to a self-inverse `InverseObjectProperties` pair, and in
`build_role_hierarchy`'s `mark_symmetric` arm. The premise recorded in the first guard's
own doc comment, *"converter only emits named-role characteristics today"*, had stopped
holding: `convert_object_property` returns `Role::inverse(..)` for `ObjectInverseOf` and
passes the polarity straight through, after which both consumers declined it. `role_id()`
already strips polarity, so both arms needed only the guard removed.

**Deliberately NOT extended to `FunctionalRole` / `InverseFunctionalRole`**, which carry
the same guard but are *not* interchangeable across polarity — they SWAP.
`Functional(p⁻)` is inverse-functional `p`; `InverseFunctional(p⁻)` is functional `p`.
Relaxing their guard identically would place the bound on the wrong role.

That sibling **is** broken, and is now #149: `InverseFunctionalObjectProperty(ObjectInverseOf(:p))`
is `Functional(:p)`, so `A ≡ ∃p.C ⊓ ∃p.D` with `C`/`D` disjoint must be unsatisfiable —
rustdl reports it satisfiable with an empty `dropped`. The obvious correction (accept both
polarities, emit the `≤1` on `role.flip()`) does **not** fix it, which localises the
problem: the axiom never reaches that arm, and a second emission site
(`derive_functional_max_cardinality` in `owl-dl-core/src/convert.rs`) owns part of the
polarity handling. Left for #149 rather than guessed at here, and pinned visibly by
`inverse_functional_on_an_inverse_role_is_still_missed` so it cannot be mistaken for this
fix's business.

Canaries in `crates/owl-dl-reasoner/tests/symmetric_inverse_polarity.rs`: each positive is
paired with the same ontology in the named spelling, because without that control a
regression breaking *both* spellings would still pass an "inverse behaves like named"
assertion. Plus an FP guard (no symmetry declared ⟹ no equivalence) so a fix that marked
roles symmetric too eagerly is caught.

Verification: fmt, clippy `-D warnings`, full test suite green; corpus soundness net every
fixture FP=0/MISSED=0 (sio 8904, wine 653, ro 158, sulo 51, pizza 112).

### Fixed — role canonicalisation silently dropped a sub-role axiom (#138)

`build_role_hierarchy` canonicalises roles before recording sub-role edges: given
`InverseObjectProperties(f, p)` it rewrites `p` to `f⁻`. `add_sub_role` records an edge
only when both canonicalised sides agree in polarity, so a plain
`SubObjectPropertyOf(p, t)` became `f⁻ ⊑ t`, failed that test, and **vanished without a
trace** — while `SubObjectPropertyOf(f, t)`, untouched by the rewrite, survived.

The observable effect, with `m ∘ t ⊑ m`, `f ⊑ t`, `p ⊑ t` and `f ≡ p⁻`:

```
A ≡ ∃m.(Pn ⊓ ∃f.Dc)        B ≡ ∃m.(Dc ⊓ ∃p.Pn)
```

`A ≡ B` (HermiT agrees) but rustdl derived **one direction only** — and **which**
direction was decided by which role the `InverseOf` was written on. Writing
`InverseObjectProperties(p, f)` instead swaps the lost entailment. Since the two
spellings assert exactly the same thing, no semantic difference can account for that;
only the rewrite can. That swap is what turned the hypothesis into a diagnosis.

The fix records the inclusion **as written** alongside the canonical one, whenever the
axiom's own two roles already agree in polarity. Sound because it is literally what the
ontology asserts, and it is the form the clause set uses — only the hierarchy is
canonicalised, so the raw edge is the one the matcher can act on. Additive: the canonical
edge is still recorded when well-formed, so whatever canonicalisation buys elsewhere
(it was introduced against a SIO false-`Unsat`) is preserved. **SIO verified unchanged at
8904 = 8904, FP=0/MISSED=0.**

This closes the second of the two defects reported externally on #128. Both of that
reporter's ontologies now answer correctly on the complete path.

Canaries in `crates/owl-dl-reasoner/tests/canon_subrole_polarity.rs` are built around the
asymmetry rather than the symptom: besides both directions, `mirrored_declaration_loses_
the_mirror_image_direction` pins that swapping the declaration must not swap which
entailment is found — a fix that merely moved the rewrite to the other role would pass a
single-spelling test. Two FP guards (drop the chain; drop the sub-role edges) catch a fix
that recorded inclusions the ontology never asserted.

### Added — early inconsistency exit, removing one of the two blockers on the role-hierarchy flip (#128)

`probe_says_inconsistent` runs AFTER the tier walk. When it fires,
`classify_inconsistent` discards the walk wholesale — every class is unsatisfiable, so
the hierarchy it just computed is thrown away. On `ore_ont_16372` that is **20.5 s of
tier walk plus 5.5 s of sweeps computed and binned**. `RUSTDL_EARLY_INCONSISTENCY_PROBE`
(**default OFF**, `=1` enables) asks first.

| `ore_ont_16372`, `RUSTDL_CLASSIFY_ROLE_HIERARCHY=1` | wall | rows |
| --- | --- | --- |
| early probe off | 31.6 s | 745 |
| early probe on | **5.9 s** | 745 (byte-identical) |

That is one of the **two** ontologies whose wall regression keeps
`RUSTDL_CLASSIFY_ROLE_HIERARCHY` (worth 313 recovered subsumptions at FP=0) default-OFF
against a "0 REGRESSED" bar — and with this it stops being a regression at all: the ON
arm (5.9 s) is now FASTER than the OFF arm (9.1 s). `ore_ont_9890` is **not** fixed and
is the harder case; its regression is genuine per-class wedge divergence rather than
discarded work.

**Two hidden gates, both found by measurement after a straight hoist did nothing.**
`unsatisfiable_idxs` is still EMPTY before the walk — those 744 unsat classes are found
BY the walk — so the probe's normal admission rejects. And there is a SECOND
`!incomplete_abox` bypass further down (the minimum-unsat-fraction guard) that likewise
rejects on a count not yet computed. Both are now threaded by an explicit
`extra_admission` parameter, `false` at the existing post-walk call site so its behaviour
is unchanged.

The early call's admission evidence is a large `NoVerdict` share of the label cache —
per-class wedge satisfiability that did not converge in its budget, the same "did not
look long enough" species the existing `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE` arm already
admits on. A wrong admission costs one bounded probe, never a wrong answer: the probe
PROVES inconsistency. It CAN change output — a proof-backed all-unsat where the late
probe was never admitted — which is a row gain at FP=0, and is why this ships default-OFF
pending the two-arm sweep.

**Two corrections to the #128 record while establishing this.** The regression is a
BRANCH STORM, not matcher cross-product: enumeration frames per match call are ≈1 in both
arms (nothing to prune), while ⊔ branches go 54k → 632k and restores 45k → 631k.
Per-branch matcher cost actually falls; the tree grows. And the all-zero phase banner that
made the cost unattributable is an artifact — `classify_inconsistent` rebuilds stats as
`{ inconsistent, fragment, ..Default::default() }`, zeroing every timer after the work is
done.

Verification: fmt, clippy `-D warnings`, full test suite green; corpus soundness net every
fixture FP=0/MISSED=0 (sio 8904, wine 653, ro 158, sulo 51, pizza 112).

### Fixed — `completeness_guaranteed()`'s Horn arm was a false certificate (#124)

`Classification::completeness_guaranteed()` returned `true` for `PureEl | Horn`. `Horn`
is a property of the **clause shape** — "no disjunctive head, nothing deferred" — and it
was being read as a property of the **run**. The two came apart:

```
X ⊑ ∃r.B,   Domain(r, ∃s.Z),   ∃s.Z ⊑ W        ⟹   X ⊑ W
```

Konclude and HermiT both derive `X ⊑ W`; so does rustdl's own `subclass X W`. But
`classify` reports **no subsumptions at all**, and the certificate read clean.
`CLAUDE.md` already recorded the underlying justification as false-as-implemented — *"the
shortcircuit ran the EL saturator, not the hyper fixpoint"* — and `saturator_complete_
fragment` had already learned this exact lesson, replacing its clausal test with a strict
allowlist "anchored to the constructs the saturator's rules genuinely process". This arm
had not.

`Horn` is now untrusted: the certificate holds only on `PureEl`, whose gate (`is_pure_el`)
carries an engine-level completeness contract rather than a clause count. The `#
fragment:` banner no longer claims completeness for Horn either — it reads "Horn clause
shape (NOT a completeness claim …)". Pinned by
`horn_clause_shape_does_not_guarantee_completeness` in `tests/completeness_contract.rs`,
using the ontology above.

**`classify --json` gained `completeness_guaranteed`.** On that same input every existing
field reads clean on a wrong answer: `consistent: true`, `incomplete: false`
(*correctly* — no deadline fired), `trusted_sat_refutations: 0` (the pair was not refuted
by a trusted `Sat`), `direct_subsumptions: []`. The miss was surfaced **nowhere**. The
new field is the honest signal and is `false` there.

It is a NEW field rather than a change to `incomplete`, because `incomplete`'s documented
contract is "a deadline fired" and callers depend on that distinction — the same reasoning
the code already gives for keeping `trusted_sat_refutations` separate. `docs/json-schema.md`
now states outright that **`incomplete: false` does not mean complete**, and that
`trusted_sat_refutations: 0` does not either.

`disjoint --json` reads `completeness_guaranteed()` directly, so it now correctly reports
`incomplete: true` on this ontology — which was #124's headline symptom.

### Fixed — the incremental Horn drain silently lost subsumptions; three missing triggers (#137)

`RUSTDL_HYPER_INCREMENTAL_FIXPOINT` (**default ON**) drains only the delta a decision
pushed, which is correct only if every rule has a trigger for every way its premises can
arrive. The non-incremental path re-seeds from the graph every pass and so masks a
missing trigger; incremental mode simply never fires the rule and reports `Sat` — and
with `trust_sat` on (also default) that spurious `Sat` is believed, the pair never
reaches the tableau, and the subsumption is lost **with no signal**.

Found by provisioning `ontologies/real/` for #133's soundness run, which activated a
test that had been skipping. Three distinct holes, all fixed:

1. **The qualified-`≤1` label trigger.** `≤1 r.C` counts only the `r`-successors
   carrying `C`, and the label can arrive *after* the edge, with no `Event::Edge` to
   notice. Every violation observed was `qual=Some(..)`, never unqualified — which is
   why functional-only corpora (galen, notgalen) never showed it. Fixed by
   `at_most_ones_qualified` + a neighbour walk in the `Event::Label` arm, mirroring the
   edge trigger's src/tgt symmetry.
2. **Merge-inherited `≤1`.** A merge copies `s_j`'s `at_most` onto the survivor without
   firing the constraint-added trigger the `Atom::AtMost` head path gets, so a survivor
   already holding ≥2 matching successors was never re-checked.
3. **The general case**, since (1) and (2) are unlikely to be the last: a completeness
   net. On reaching quiescence `horn_fixpoint` re-seeds once and re-drains, so a rule
   whose premise arrived without a trigger still fires. Sound by construction — it can
   only add entailed facts, i.e. only turn a wrong `Sat` into `Unsat`. Gated by
   `RUSTDL_RESEED_VERIFY` (**default ON**, `=0` reverts).

**The net is load-bearing 142 times on `sio` and twice on `ro`**, so the drain's
incompleteness is widespread; it happened to change a verdict only on pizza. A residual
hole therefore remains — `stats.reseed_recovered` counts it and `RUSTDL_RESEED_PROBE=1`
prints each occurrence. It is deliberately a COUNTER, not a `debug_assert`: asserting
"no trigger is ever missing" fires immediately, because that is exactly what is still
false. Finding the last trigger is follow-up work; the verdict is correct either way.

**Two completeness recoveries, both oracle-confirmed:**

- **`pizza` closes the corpus net's last MISSED: 111/112 → 112/112, FP=0, MISSED=0.**
  `SpicySalamiPizza ⊑ SpicyPizza` (HermiT and Konclude both derive it) was being dropped
  on the default config. Every curated-corpus fixture is now MISSED=0.
- **A pinned known-miss now derives.** `dkey_collapse_broadcast`'s
  `KNOWN-MISS-forall-super-value-sub` — `∀f.DataOneOf("a")`, `p ⊑ f`, `p(i,"b")` — is
  logically inconsistent and rustdl reported it consistent. Its own comment said to flip
  the expectation once the gap closed; done. Note the asymmetry that makes this a #137
  fix and not a data-property one: `RUSTDL_HYPER_INCREMENTAL_FIXPOINT=0` still misses it.

Cost, A/B-able via the flag: `sio` 1.07 → 1.15 s (+7%), `ro` 0.30 → 0.60 s, `pizza` and
`wine` unchanged.

**The gate that should have caught this was passing vacuously**, which is the more
transferable lesson. `incremental_fixpoint_identity.rs` is described as the "durable
byte-identity gate" on this flag, and its only fixture that ever caught a real bug was
the **gitignored** `ontologies/real/pizza.ofn` — absent in CI and in every fresh
checkout, while its `compared >= 2` guard was satisfied by two checked-in bench fixtures.
So it reported `ok` for as long as nobody provisioned the corpus by hand. The pizza pair
is now reduced to a 7-class fixture and **checked in** at
`crates/owl-dl-cli/tests/fixtures/incremental/qualified-card-forall-union.ofn`; verified
with pizza moved aside that the gate fails on it under `RUSTDL_RESEED_VERIFY=0` and
passes with the net on. Same pattern as the `[fp0]` net's "9 of 22 fixture blocks could
skip while still reporting ok" — worth auditing the other gitignored-fixture gates.

### Fixed — a role chain leg could not be walked through an inverse-equivalent edge (#128)

`apply_role_chains` resolved each chain position against raw edge labels *and*
directions: a `Named(r)` position read only `r`-labelled out-edges. So a chain whose
first leg had to be traversed **backwards** never fired, even when an
`InverseObjectProperties` declaration made that hop an identity rather than an
assumption. `SymmetricObjectProperty(r)` lowers to `InverseObjectProperties(r, r)`, so
symmetric roles were the common way to hit it — the reported shape was

```
Symmetric(coOccursWith),  coOccursWith ∘ precedes ⊑ precedes
DiscomfortT1a ≡ Discomfort ⊓ ∃coOccursWith.Yawning ⊓ ∃precedes.Pain
DiscomfortT1b ≡ Discomfort ⊓ ∃coOccursWith.(Yawning ⊓ ∃precedes.Pain)
```

where `HermiT` reports the two classes equivalent and rustdl reported only
`T1b ⊑ T1a` — the direction that reads the chain forwards. `T1a ⊑ T1b` needs the chain
to fire at the `Yawning` witness `y` through `coOccursWith(y, x)`, which exists purely
by symmetry.

Chain legs now accept an opposite-direction edge whose role is a declared inverse of
the wanted one, via the same `are_declared_inverses` predicate `edge_satisfies` already
used for the cross-polarity concept-level match — so the chain rule and the `∃`/`∀`
matcher no longer disagree about which edges exist. `r ≡ s⁻` is an equivalence, so the
extra hop derives nothing a model could refuse.

**Both reads compose with the role hierarchy**, because nothing materialises super-role
edges: `apply_role_rules` adds concept *labels* and `add_edge` records only the exact
role, the rest of the tableau consulting the hierarchy lazily via `edge_satisfies`. So
forward accepts any `q ⊑ wanted`, and reverse accepts a `q` reaching some super-role
that is a declared inverse of `wanted`. Load-bearing, not theoretical: with `q ⊑ co`,
`Symmetric(co)` and `co ∘ p ⊑ p`, deriving `∃q.Y ⊓ ∃p.Pn ⊑ ∃q.(Y ⊓ ∃p.Pn)` needs
`q(x,y) ⇒ co(x,y) ⇒ co(y,x)` before the chain can fire, and no EL closure can rescue it
because symmetry is out of fragment. Every accepted edge is licensed by a `⊑` or a `≡`;
`has_inverse_pairs()` short-circuits the whole reverse path on an inverse-free ontology.

> **RETRACTED CLAIM.** An earlier revision of this entry said the two negative tests
> were "FP guards … that a blanket *read in-edges too* fix would trip". **They were
> not.** Both fixtures declared no symmetry and no inverse pair, which makes them pure
> EL: `is_subclass_of` returns the saturation-closure verdict and `chain_leg_targets`
> never executes. Mutating the reverse read to `true || are_declared_inverses(..)` — the
> exact unsound fix they were said to catch — left **all six tests passing**. Found by
> an adversarial review, not by the suite.
>
> Two lessons are now written into the test file. (1) **Every tableau fixture must be
> out of the EL fragment**, or it pins the saturator instead of the code under test —
> and an EL-derivable *positive* is masked the same way, which is why a chain-plus-
> sub-role "control" cannot demonstrate anything about the chain rule. (2) Leaving EL is
> harder than it looks: `BareRoleDecls` admits an inverse/symmetry declaration over a
> role no axiom can *read* as semantically inert, so a pair over unused roles keeps the
> ontology pure EL. The declaration has to be over an **observable** role.
>
> The suite is now 8 tests, all non-EL, and the file records the acceptance criterion:
> **a test that survives that mutation is not a guard.** Both negatives now fail under
> it, and under a second mutation that walks `super_roles` without checking the inverse
> partner.

`is_subclass_of` now answers the reporter's ontology correctly in both directions.
**Default `classify` still does not** — it never reaches the chain rule on this shape,
because the hypertableau wedge decides the pair first and the wedge's `role_matches`
can traverse a symmetric edge backwards only when the role hierarchy is threaded in,
which happens solely under `RUSTDL_CLASSIFY_SAME_TIER=1` (documented "DEFAULT OFF —
sound (FP=0) but corpus-invisible and ~2× wall"). #128 is the counterexample to
"corpus-invisible", so that default is now a live question rather than a settled one.
The remaining gap is pinned — visibly, not `#[ignore]`d — by
`default_classify_still_misses_the_symmetric_chain_leg`, and the wedge additionally has
no notion of `InverseObjectProperties` between two *distinct* roles at all.

Closure-identical on every ontology available offline (94 files: `bench-corpus`, the
`docs` reduced cores, and the 87 bench fixtures — 0 changed), and the 87-fixture
ROBOT/HermiT-oracle differential suite still passes.

**Corpus soundness net: run, and byte-identical to a pristine-HEAD baseline.**
`./scripts/run-soundness-diff.sh` was run twice over freshly provisioned fixtures —
once on this change, once on a `HEAD` worktree sharing the same `ontologies/real` — and
the `[fp0]` manifests, the per-subsumption MISSED/FP lists, and the failure sets all
diff clean. `ro 158=158`, `sio 8904=8904`, `sulo 51=51`, `wine 653=653`, all
`FP=0 MISSED=0`, and `family` inconsistency detected. Those four exactly reproduce the
reference values recorded in `CLAUDE.md` from oracles generated here by a different
Konclude build, which is the pipeline-validation control that makes the rest of the run
trustworthy.

Three provisioning notes, because the standing advice "just run the fetch script" did
not hold and cost most of the debugging time:

- **`protege.stanford.edu` is unreachable**, so `fetch-real-ontologies.sh` dies at
  `pizza` under `set -e` and silently skips `ro`, `go-basic` and `wine` behind it. Fetch
  those separately; the repo's own `bench-corpus/pizza.ofn` substitutes for pizza.
- **That `pizza.ofn` carries two `Import(...)` declarations** (`w3id.org/sulo`,
  `w3id.org/ontostart/pro`) and ROBOT hangs resolving them, which is what looks like a
  wedged oracle build. Convert from an import-stripped copy: rustdl never resolves
  imports either, so both sides then see the same axiom set.
- **This pizza is NOT the fixture behind the reference `pizza 499`.** It is the
  *ontostart* pizza and closes at 111/112, so treat 499 as belonging to a different
  file. Its lone `MISSED: SpicySalamiPizza ⊑ SpicyPizza` needs a disjunction under a
  nested existential (`∃hasDirectPart.∃hasFeature.(SpicyHot ⊔ SpicyMedium)`) plus
  `sulo:hasDirectPart ⊑ sulo:hasPart` from the unresolved import — nothing to do with
  role chains, and **present identically on the baseline**.

**ORE 2015 harness: 0 false positives over 6.4M derived subsumptions, closure-identical
to baseline.** Re-run in full on the final code (both binaries rebuilt on the
horned-owl 3.0 base, so internally consistent): 610 ontologies, **604 SAME / 6 DIFF**,
463 with both binaries completing — 6,423,849 rustdl vs 6,428,115 oracle subsumptions,
FP=0 on both sides, and **every one of the 6 DIFFs a measurement artifact**:

- 4 are TIMEOUT-vs-completed flips at the 90 s cap, in *both* directions (3 favouring
  the fix, 1 the baseline) — scheduling noise, and the completing side is FP=0/MISSED=0
  in each.
- `ore_ont_12451` exhausts the harness's own 32 GB `ulimit -v` guard on **both**
  binaries; only *which* limit landed first differed (SIGKILL vs the `ulimit`'s
  "memory allocation of 12 bytes failed" abort). It is not a code panic — worth knowing,
  because a bare `PANIC` row in a sweep reads like one.
- `ore_ont_7532` showed `MISSED 2 → 1`, which looked like a **recovery** and is not:
  at a 300 s cap both binaries report `10552/10553 MISSED=1` identically, 3/3 runs. The
  90 s row was the *baseline* losing a subsumption to the 200 ms per-pair budget under
  contention. A wall-clock budget produces apparent wins as readily as apparent
  regressions, so treat any single-row MISSED delta as unmeasured until it is re-run
  uncontended. The corpus net covers 6 ontologies; the change deserved the pool. Scoped
to the 628 ontologies where the fix can even fire — a chain leg (explicit
`ObjectPropertyChain`, or `TransitiveObjectProperty`, which lowers to `r∘r⊑r`) meeting
an inverse-equivalence on the **same role** (142 + 616 of the pool's 1920; filtering
same-role rather than same-file cut 692 candidates to 616). Konclude oracles built for
610; 463 had both binaries complete:

| metric | baseline | fixed |
| --- | --- | --- |
| rustdl subsumptions | 6,227,229 | 6,227,229 |
| oracle subsumptions | 6,231,495 | 6,231,495 |
| false positives | **0** | **0** |
| MISSED | 4,266 | 4,266 |

Zero rows differ in closure size, FP or MISSED. FP was the whole risk direction — the
change only ever *adds* derived edges — so this is the result that matters.

**Run it PAIRED, not as two sweeps.** `RUSTDL_TEST_PAIR_MS` is a WALL-CLOCK per-pair
budget, so a contended run does less work per pair and reports more MISSED; diffing a
fixed-tree sweep against a separately scheduled baseline lets scheduling noise
masquerade as a code difference. `scripts/ore-fp-sweep.sh` runs one binary, so a
before/after built from two of its runs is not a valid comparison. Both binaries must
run back-to-back on the same ontology in the same worker slot. Even paired, 3 of 610
rows came back DIFF — every one a TIMEOUT-vs-completed flip at the 90 s cap, splitting
2:1 in *opposite* directions. Re-run serially at a 900 s cap, **two of the three** agree
exactly (`ore_ont_16283` 57877=57877, `ore_ont_7416` 195531=195531, FP=0/MISSED=0); the
third, `ore_ont_9684`, times out on BOTH binaries and yields no closure data either way
— counted as missing, not as agreement.

That third row is worth keeping in mind when reading any wall-capped result: the fixed
binary *completed* `ore_ont_9684` in under 90 s while 8 ontologies contended for the
box, then failed to finish it in 900 s with the machine to itself. A wall-clock per-pair
budget makes total runtime **non-monotone in available CPU** — with less CPU, more pairs
blow their 200 ms deadline and get abandoned early, so the run ends sooner having done
less. Timeout counts from these sweeps are therefore not a stable property of an
ontology, which is a second reason (beyond MISSED comparability) to pair the binaries
rather than trust either run's timeout set on its own.

Coverage, stated as data rather than a pass: **463 of 628 (74%)** compared. 146 hit the
90 s cap on at least one binary; 18 never got an oracle (Konclude OOM under a
deliberate 12 GB no-swap cap — 552 MB down to 2.7 MB, largest `ore_ont_7192`). Those
165 are missing data.

Two operational notes for anyone re-running this. The pool lives at
`/data/dumontier/ore-run` on the Linux host, not the `~/data/ore-run` that
`ore-oracle-setup.sh` assumes, and `ore-fp-sweep.sh`/`ore-fragment-prepass.sh` carry
hardcoded `/Users/micheldumontier/...` paths — they only run on the Mac. And **cap
container swap, not just container memory**: 8 Konclude containers at `--memory=24g`
drove this host from 0 to 45 GB of swap (of 57) at ~55 MB/s sustained swap-out, because
a cgroup memory limit does not prevent host paging — it *causes* reclaim, which the
kernel satisfies by swapping. `--memory-swap` equal to `--memory` makes an oversized
ontology OOM in seconds and be recorded, instead of quietly paging a box that runs
production services. Swap held at 0 for the entire re-run.

Still NOT VERIFIED for want of fixtures, unchanged by this work: `galen`, `notgalen`,
`alehif-test`, `ore-10908-sroiq`, `ore-15672-shoin`, `shoiq-knowledge`, `bibtex`, and
the four `*-stripped` corpus entries. The net's 7 failures are exactly those
fixture-absence panics, on both trees. `~/eval-tools` and `~/data/ore-run`, which
`CLAUDE.md`'s 2026-08-25 note relies on to reconstruct four of them, do not exist on
this host.

## [0.4.28] — 2026-09-05

Three fixes, all in the completeness/verification direction, and every one of them changes
output on a shape where rustdl previously answered **silently** and wrongly — `dropped`
empty, `incomplete: false`, the entailment simply never derivable. Full notes:
`docs/releases/v0.4.28.md`.

### Fixed — `DataUnionOf` in a `∀`/range position was dropped whole (#42 item 1, `3914b1a` + PR #106)

`DataSomeValuesFrom(p, DataUnionOf(…))` always worked (it lowers to a class-level
disjunction), but a union in a **universal**, range or counting position cannot be split
that way, so the parser chain matched nothing and the whole axiom dropped.
`∃p.{5} ⊓ ∀p.({1} ⊔ {2})` and `∃p.{7} ⊓ ∀p.([0,5] ⊔ [10,15])` both reported satisfiable
where Konclude derives unsatisfiable.

Enumerations flatten by a **logical identity** (`DataOneOf(a) ⊔ DataOneOf(b)` *is*
`DataOneOf(a,b)`). Intervals have no such single-range form, so the integer `DKey` bucket
now holds an `IntSet`; every operation is a quantified lift of the scalar one and a
one-component set encodes to the historical untagged IRI byte-identically, so pre-existing
keys are unaffected. **Mixed enumeration/interval unions become exact for free** — on a
discrete space `{v}` *is* `[v,v]`.

Integer discreteness is load-bearing: touching components merge only because integers have
a successor, so this does **not** transfer to `xsd:float` / `decimal` / `date` /
`dateTime`, which still drop. So do unions carrying any member no integer interval set can
express — those drop **whole and visibly** (`dropped` non-empty), never narrowed.

### Fixed — a role chain's range must reach the end of the chain (#84, PR #104)

`Chain(t,u) ⊑ r` + `Range(r,F)` + `C ⊑ ∃t.∃u.A` + `∃t.∃u.F ⊑ D` entails `C ⊑ D`, and
`classify` reported only `F ⊑ G` with `incomplete: false`. Konclude misses it too; HermiT
confirms it. Fixed as a fold keyed on the ordered **role pair** (`chain_ranges[(a,b)]`),
consumed only where the composed edge provably exists — folding into `effective_ranges[u]`
would be unsound. **Known residual:** a chain composed from two chains (`t∘u ⊑ r`,
`r∘v ⊑ s`) never forms the composed key; pinned as the fixture `chaincompose.ofn`.

### Fixed — the Protégé proof view verified nothing (#56, PR #105)

The justification surface verified every displayed axiom against the source ontology
(fail-hard); the proof surface handed cited axioms straight to the view, unguarded — two
surfaces making the same anti-fabrication promise, one of them unchecked. Only `axioms[]`
is verifiable (a node's conclusion and intermediate premises are **derived**; verifying
those rejects every proof), and `justification_fallback` carries literal axioms too, so it
is verified wholesale. Both surfaces now share one implementation of the check.

## [0.4.27] — 2026-09-05

One engine fix, two fixes to the self-verification instrument, and a packaging fix. The
instrument work is the headline: `verify-el` went from **0-for-8** on its own headline
claim to reporting **zero false positives corpus-wide**.

### Fixed — range × enumeration DKey disjointness was never seeded (#42 item 2, PR #100)

`DataHasValue` and facet restrictions lower into a datatype's **range** bucket;
`DataOneOf` lowers into a separate **enumeration** bucket. Disjointness was seeded
*within* each bucket and never *across*, so `∃p.{5} ⊓ ∀p.{1,2}` did not clash even though
5 ∉ {1,2} — `classify` reported the class satisfiable where HermiT called it
unsatisfiable. Same shape as #86 (cross-**datatype** range × range), one level down.

`xsd:string` was unaffected, and that asymmetry is what found it: both string forms lower
to one `StrSet`, so they were already compared. **Not a dropped construct** — `dropped`
was empty on every probe; the axioms converted and the clash was merely never derivable,
which is why #42 recorded it as "only `xsd:string` enums are handled".

Integer / decimal / double / float / date / dateTime probes go sat → **UNSAT**, every
value-inside-the-enumeration control stays satisfiable. Same-datatype pairing only, which
is what keeps `contains` exact; the cross-datatype case stays a deliberate sound MISS,
pinned by a canary to **flip, not delete**.

### Fixed — `verify-el` reported 8 `Violated` verdicts and all 8 were its own (#87)

The crate's headline claim is that a `Violated` is a real engine defect. On the corpus it
was **0-for-8**. Two mechanisms, both fixed:

**F5 — a truncated model cannot support a defect claim.** `fold_build_reasons` kept
`Violated` when a build reason said the model was cut. A truncated model is smaller than
the axioms describe, so an axiom that would have been witnessed cannot be, and the
violations are artifacts. Four 50k–60k-class ontologies with 20,292–92,573 "violations"
now exit 3 (no verdict) instead of 2. Deliberately narrower than "any reason": a
*localized* gap leaves a violation meaningful.

**F4 — `⊤ ⊑ C` never reached model elements.** `required_atoms` on `⊤` returns an **empty**
antecedent, and the builder read empty as "no rule" when it means "fires on every
element". Four ontologies whose violation counts equalled their `owl:Thing`-LHS axiom
counts exactly now verify with 0. Fixed at the `FiniteModel::intern` chokepoint plus
universal-rule firing, so `⊤ ⊑ ∃r.C` is materialised too.

**F4 and F2 were one mechanism** — F2, a separately-documented builder false positive, is
closed by the same fix.

Corpus re-scan, all 1,920: **violated 8 → 0**, verified 358 → 362, unresolved 1,357 →
1,361, timeout 196 unchanged. The deltas are +4/+4/−8 on exactly the right ontologies with
nothing else moving.

This makes `verify-el` usable **unattended** as a D10 hunter. It does **not** mean no
engine defects exist: coverage is 19% (bounded by the pure-EL fragment restriction, not
defect density), 196 ontologies are UNMEASURED rather than passing, and F1/F3 remain live
builder false-positive mechanisms — so a `Violated` is now a lead requiring adjudication
rather than one guaranteed to be spurious.

### Fixed — the Protégé plugin registered nothing (#79, PR #101)

`plugin.xml` was not well-formed XML, so Protégé's "XML contribution" failed and the
plugin was never installed.

### Added — `examples/clause_stats_probe`

Nothing surfaced the clausifier's `deferred` count — the `# fragment:` banner folds it
into a three-way verdict that reads `out-of-EL` whether the count is 0 or 50. It also
computes a match-plan refusal census without running the engine, which is how ontologies
that stall *in* reasoning can be measured at all.

### Changed — `owl-dl-cli` yanked from crates.io (all five versions)

`0.1.0`–`0.3.0` are yanked as of 2026-09-04. `cargo install owl-dl-cli` now fails with
`could not find owl-dl-cli in registry crates-io with version *` instead of silently
installing the June `0.3.0`, which predates every soundness and completeness fix since —
including the three in 0.4.26. The crate is `publish = false` and was frozen at `0.3.0`
while the project reached `0.4.26`.

**All five, not just the newest:** yanking only `0.3.0` would have made `cargo install`
resolve `0.2.2`, i.e. something older. Safe to do — 0 reverse dependencies, so no build
anywhere resolves it — and reversible via `cargo yank --undo`. Registry state only; no
code change. The CLI ships as release binaries.

## [0.4.26] — 2026-09-04

Three fixes, all of them **wrong answers on the default path**, all found by chasing a
`classify`-vs-`subclass` disagreement to its root rather than to a flag. Two were the
same shape one construct apart; the third was one line in the wedge's matcher.

### Fixed — `classify` missed an unsatisfiable class when the cardinality qualifier was COMPLEX (#91, PR #98)

`A ⊑ ≤1 r.(B ⊓ C)` with `A ⊑ ≥2 r.(B ⊓ C)` makes `A` unsatisfiable. Konclude, HermiT and
rustdl's own `sat A` all agreed; `classify` reported `unsatisfiable: []`.

classify's unsat probe trusts the wedge's `Sat` unless `needs_verify` fires, and that
expression already carved out two constructs the wedge cannot count —
`data_counting_classes` (concrete-domain) and `nominal_counting_classes` (#49, whose own
comment reads *"Same defect one construct over"*). This is one construct further again:
`cardinality_qualifier` Tseitin-names a complex filler, so the wedge counts a synthetic
name without relating it to the members and cannot see that the `≤` and `≥` range over
the **same set**. With a *named* filler it can, which is what isolates this to the
qualifier shape rather than to cardinality.

**"No flag recovers it" was the diagnostic clue, not a dead end.** The three flags tried
on the issue (`RUSTDL_HYPERTABLEAU_TRUST_SAT=0`, `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`,
`RUSTDL_SPIKE_CARD_ATOM=1`) all target the *subsumption* path; this lives on the
*satisfiability* probe, which had no escape hatch for the construct.

New `RUSTDL_COMPLEX_QUALIFIER_VERIFY`, **default ON**, `=0` reverts. Sound either way —
it only swaps a wedge `Sat` for the complete tableau path, so being wrong costs wall
time, never an answer.

### Fixed — `classify` silently dropped `ObjectHasSelf` constraints, in or out of a `∀` (#90)

`eval_order` built a *tree* over each clause's role atoms and **refused** any body whose
atom targeted an already-bound variable. A refused body got **no match plan at all**, so
the clause never fired and its constraint went unenforced — the wedge returning a `Sat` it
was not entitled to give. Such an atom is not unsupported: with both endpoints bound there
is nothing to enumerate, so it is a **filter**, a check that the edge exists. Now
collected as `ClauseMatchPlan::filters` and evaluated at the leaf.

Two distinct refusals, which is why the issue's three reproducers did not share a
mechanism and one patch could never have settled them: `NotTree` for the self-loop
`R(y,y)`/`R(X,X)`, and `Disconnected` for `∀p.(¬Self ⊔ ¬Z)`, whose naming clause sat on a
successor variable nothing binds. Anchoring that clause alone had been measured as a
no-op — correctly, because on `X` the body becomes `R(X,X)` and the *other* refusal then
discarded it. Both halves are fixed (`OrderReject::NotTree` is now unconstructible and
deleted).

**The `∀` in the issue title was incidental.** `U ⊑ ∃r.Self` + `U ⊑ ¬∃r.Self` — two
axioms, no `∀` anywhere — was missed too, with Konclude reporting
`EquivalentClasses(owl:Nothing, U)`. The issue had ruled that case out because its control
was checked with `rustdl sat`, which passes; the defect was in `classify`. No flag
recovered it; only disabling the wedge did, which is what localised the fault.

### Fixed — `¬∃R.Self` at head position was deferred out of the wedge theory

`emit_head`'s `Not` arm handled only an *atomic* inner, so `body → ¬∃R.Self` hit
`defer("head-not-nonatomic")` and the axiom left the wedge theory entirely — a silent
drop. `head_atom_for` already carried the disjunct-position equivalent, which is exactly
why `∀p.(¬Self ⊔ ¬Z)` clausified completely while the single-literal `∀p.¬∃r.Self` did
not. Emitted now by appending `Role(R,var,var)` to the enclosing, already-anchored body.

### Added — `examples/clause_stats_probe`

Nothing surfaced the clausifier's `deferred` count: the `# fragment:` banner folds it into
a three-way verdict that reads `out-of-EL` whether the count is 0 or 50, and
`classify --json` omits it. All four of #90's fixtures printed an *identical* banner while
their deferral counts were 2, 0, 1 and 0 — that probe is what split the defect. It also
computes the match-plan refusal census without running the engine, which is how the
ontologies that stall *in* reasoning could be measured at all.

### Notes on the evidence

**Direction of risk is inverted for all three fixes** — each *adds* constraints, so the
failure mode is a false POSITIVE rather than a miss. Every one carries an
oracle-adjudicated negative control, not an assumed one.

**ORE is inert for all three, and that is the headline.** #98 fires on 4 of the 497
cardinality-bearing ontologies and the main tableau *confirms* the wedge on every one —
no new unsat anywhere. #90's refusal census over all 1,920, by two independent
instruments, finds **0 addressable**. So the corpus gates are non-regression evidence
only; the real evidence is the canaries plus Konclude/HermiT. `ro.ofn` is the one place
#90 is observable on real data: **6 refusals → none**, six clauses moving from
silently-ignored to enforced, with its oracle-verified closure unchanged at 158=158.

## [0.4.25] — 2026-09-03

### Added — `is_consistent_with_timeout`, a deadline-bearing consistency check (#95)

Every other reasoner entry point had a bounded form; `is_consistent` had none, so a
consistency check could neither be bounded nor report that it gave up. Returns
`Ok(Some(false))` when a clash was WITNESSED, `Ok(Some(true))` for consistent at
`is_consistent`'s trust level, and `Ok(None)` when the budget was exhausted.

The unbounded path already timed out internally and reported `true` — a sound
under-approximation, but an invisible one, so the caller could not distinguish a real
verdict from a spent budget. `None` is the point. The budget is honoured end to end:
a first cut left the ABox-saturation pre-check unbounded on the grounds it was cheap,
and `family.ofn` then overran a 500 ms budget by 2.3× (1.17 s); it now receives the
caller's REMAINING budget rather than being skipped.

### Added — `is_instance_of` / `instances_of` report truncation (#96)

Both point queries discarded a truncation flag `instance_check_reporting` already
computed one call down, so a caller got `Ok(false)` with no way to tell a refutation
from a timeout and a slow query silently became a negative answer. The only workaround
was running all of `realize` to read `incomplete()`. Adds `is_instance_of_reporting`
and `instances_of_reporting`, and makes the reporting forms THE implementation so the
originals are thin wrappers — one code path, not two.

A PAIR rather than `Option<bool>` deliberately: `(true, true)` is possible and is still
a SOUND positive, since the membership was proved even though something else was cut.
Only a `false` answer is called into question. For `instances_of` the flag is sticky
across the loop — any cut probe means the SET may be short, though every member present
is sound. The saturation fast path returns `incomplete = false` by construction.

### Fixed — `classify` reported `consistent: true` on inconsistent KBs (#97)

`classify --json` reported `"consistent": true` on ontologies that `rustdl consistent`,
Konclude AND Kobayashi-MaRust all call inconsistent (`ore_ont_16321`, `ore_ont_4198`) —
two surfaces of one binary giving opposite answers, in the worst form of that shape,
since a consumer reading `consistent: true` builds every downstream entailment on a KB
with no models. Both now report `consistent: false` with 40 unsatisfiable classes.

The clash sits at a DATA SUCCESSOR (a `DataPropertyRange` violated by an assertion), so
`abox_saturation` — which propagates over NAMED individuals with no witness generation —
cannot reach it by construction rather than by budget. **The fix was much smaller than
predicted:** the verdict already existed as `consistency: wedge Unsat` and simply was not
consulted from classify. The design record called a `decide(Top)` probe here a measured
dead-end, but that applies to an UNBOUNDED probe; the wedge route is bounded and measures
2.34 ms on pizza. This also closes the classify-surface residual recorded in
`docs/known-limitations/dkey-numeric-buckets-are-not-disjoint.md`.

### Added — the `rustdl` umbrella crate, and crates.io publishing on tag

`rustdl` is a new crate re-exporting `owl-dl-reasoner`'s API **and** the exact
`horned-owl` it is built against, so `cargo add rustdl` is one dependency. **It is NOT
published in 0.4.25** — crates.io cannot configure a trusted publisher for a crate that
does not exist yet ("initial publish requires an API token", and there is no PyPI-style
pending publisher), and a trusted-publishing token is scoped to crates that have one, so
including it would have published the other five and then failed. It ships to crates.io
by one manual `cargo publish -p rustdl` after this release, then gets its trusted
publisher; the sequence is recorded in `publish-crates.yml`'s header. That fixes a
live documentation bug: `owl-dl-reasoner` takes `horned-owl` types in its signatures
without re-exporting the crate, and `cargo add horned-owl` resolves 3.x against its
`^1.4`, so the README's own example failed with a type mismatch. It has no `[[bin]]` —
`owl-dl-cli` stays unpublished because it depends on a `[patch.crates-io]` fork of
`horned-owl`, so the CLI comes from the release binaries.

`.github/workflows/publish-crates.yml` publishes five crates on a `v*.*.*` tag via
crates.io trusted publishing (OIDC, no stored token), ref-restricted to `main` and `v*`
tags, with a preflight that fails on a tag/version mismatch or an already-published
version. Publishing had lapsed after 0.3.0 while tags ran to v0.4.24.
`scripts/bump-version.sh` bumps the version across all nine places it is written and
refreshes `Cargo.lock`, which `--locked` publishing requires.

## [0.4.24] — 2026-08-29

> The three entries below were left in `[Unreleased]` when v0.4.24 shipped and were
> moved here on 2026-09-03. They are in v0.4.24: `canonical_order` (df6c754,
> 2026-08-17) and `find_repairs_prepared` (3160a1e, 2026-08-18) are both ancestors of
> the v0.4.24 tag. Listing them under 0.4.25 would have credited already-released work
> to a later version.

### Changed — repair/laconic reuse the prepared justification state

`find_repairs` derived the logical-axiom split **twice** per call (once inside
`find_all_justifications`, once again to verify candidate repairs), and
`find_all_laconic_justifications` re-split the whole ontology once per regular
justification. Both now take the split from one `PreparedJustifier`. New
`find_repairs_prepared(&PreparedJustifier, q, max)` lets a batch caller reuse it
across queries too, and `rustdl report` uses it — one prepared justifier now serves
both the justify and the repair half of every root, where it previously re-derived
per root and per half. Results are identical (`report` output byte-identical on the
multi-root fixtures; a canary pins prepared repairs to the one-shot ones). No wall
change is claimed: on ontologies small enough for `report`'s per-root loop to be
reachable locally, this work is dominated by the entailment checks in repair
verification, and interleaved timing is flat.

### Added — `PreparedOntology`: reuse justification state across queries

`justify`/`justify_all` reload and re-derive per-ontology state (parse,
logical-axiom split, fragment classification) on every call. `rustdl.prepare(path)`
and `rustdl.prepare_bytes(data, format=...)` do that work once and return a
`PreparedOntology` whose `.justify(query)` / `.justify_all(query, max)` reuse it,
amortizing the setup across many justifications of the same ontology. Results are
identical to the one-shot functions. On the reasoner side this is
`justify::PreparedJustifier::{prepare, find_one, find_all}`, sharing the
`QuickXplain`/HST search with `find_one_justification`/`find_all_justifications`
(which keep classifying the fragment only on the entailed path, so a not-entailed
one-shot query costs no more than before). `rustdl report` now prepares once and
reuses it across all roots instead of re-deriving per root. The
`PreparedOntology` Python object is unsendable — use it from the creating thread.

### Fixed — justification output was not reproducible run-to-run

`SetOntology` is backed by a `HashSet` whose hasher std seeds per PROCESS, so
`logical_axioms` yielded the ontology's axioms in a different order on every run.
`QuickXplain` and the HST follow their input order, so the same query reported the
same justification's axioms in a different order each run — and where several
minimal justifications exist it could return a different (equally valid) one, or a
different subset of them under a `max` cap. `localized_candidates` now returns the
search input in a canonical, content-derived order, making `justify`,
`justify --all`, `repair`, `report` and the Python surface byte-reproducible.
Selection and ordering only — the axiom *sets* are unchanged.


### Fixed — `≤n` merge-pair choice was deterministic (a real false positive) (#76, #77)

The SROIQ `≤`-rule is don't-know nondeterministic over *which* pair to merge, but `apply_max`
took the first non-distinct pair and never reconsidered. When that choice clashed the branch
died and a satisfiable concept was reported unsatisfiable — a spurious subsumption.
Reproduced on **pizza** (`Margherita ⊑ InterestingPizza`). Candidate merges are now tried
behind a checkpoint and rolled back on an immediate clash.

### Fixed — negated-disjunct naming clause was unanchored (#78, #83), closing #66

`head_atom_for`'s `Not` arm emitted the fresh-`Q` naming clause on `var` (the successor
variable) when the clause states a *universal* property of `Q`. On `var` it carried neither an
`X` atom nor a `Role` atom, so it was unmatchable and never fired, and the wedge returned `Sat`
on genuinely subsumed pairs. One line: `var` → `X`. Closes #66, where `classify` omitted a
subsumption rustdl's own `subclass` proved.

### Fixed — `∃R.{a}` antecedents now absorb (#70, #71)

A two-axiom ontology ran for hours: the residual's `Q` disjunct is generating, and
`is_blocked_anywhere` refuses to block a nominal node, so nothing ever blocked (0 blocks in
127,708 calls). `RUSTDL_NOMINAL_EXISTS_ABSORPTION`, default ON.

### Fixed — `rdf:langString` values reached the reasoner for the first time (#72, #75)

Previously dropped at conversion, making a language-tagged value unconfirmable by any route.
Keyed on the **pair** (lexical form, language tag) in its own DKey bucket. Also:
`inferred_data_property_values` dropped `lang` *then* deduped, losing whole assertions.

### Fixed — `ObjectPropertyRange` folds into nested existential witnesses (#81)

Two lowering sites dropped the role's range, so `∃u.W` under `Range(u,G)` built a witness
carrying `W` but not `G` and downstream `W ⊓ G` triggers never fired; the reproducer
returned zero rows with `incomplete: false`. Unflagged — given `Range(R)`, `∃R.B` and
`∃R.(B ⊓ Range(R))` are the same class, so the fold is a logical identity. Two-arm
1,920-ontology sweep: 0 regressions, 0 answer changes.

### Fixed — two-way marker for nested existential / min RHS bodies (#80, #82)

### Added — `owl-dl-verify` and `verify-el`

Phase 1 negative-certificate verifier: a verified canonical model plus an independent
evaluator. Plus `RUSTDL_NOMINAL_COUNTING_VERIFY` (#49), which declines to trust a wedge `Sat`
over a nominal-bounded filler.

### Gates

Full sweep (1,920 × 2 arms): **0 answer changes**, 0 genuine `ok → dnf`. MISSED net vs
Konclude ∪ HermiT: **2843 → 2777 (−2.32%)**, **FP 0**, 3 ontologies improved, 0 regressed.
Corpus verdict gate: 0 flips, 0 lost. See `docs/releases/v0.4.24.md`.

## [0.4.23] — 2026-08-22

Changes what three surfaces emit (unlike 0.4.22, which was byte-identical).

### Fixed — `realize` emitted synthetic DKey classes as real types

`urn:rustdl-dkey:` filler classes live INSIDE the class vocabulary, so the
`< num_user_classes` bound did not exclude them and neither did the unsat filter. On
`ore_ont_16372`, `realize` reported a DKey IRI for 23 individuals — 23 of 23 type pairs,
100% of that ontology's output — in both `types` and `direct_types`. Now 0. Closes the
hazard #68 documented but could not reproduce; the reproducer came from grepping ~1,250
realize outputs already on disk. The guard is applied AFTER `.enumerate()` at all three
sites, since filtering the id space before it would reintroduce the aliasing bug #68 fixed.

### Fixed — classify DKey id-aliasing false positive (#67, #68)

Validated across 663/663 data-property-bearing ORE ontologies: 0 DIFFER / 0 REGRESSION /
0 RECOVERY.

### Added — `realize --json` `witness_prune_active`

The pseudo-model prune could discard an entailed type **silently** — `incomplete` stays
`false`, because no probe is cut and the prune never asks. Additive, so `schema_version`
stays 1, matching the convention used when `incomplete` was added.

### Changed — `RUSTDL_INVERSE_FUNC_MAX` OFF → ON (`=0` reverts)

What unblocked a flip that was measured-and-**rejected** on 2026-08-18 was a *consumability
gate*, not more budget. The three blocking ontologies carry 8 `InverseFunctionalObjectProperty`
each and **zero** `ObjectPropertyAssertion`, so the GCI put an `at_most` on eight inverse roles
across 288–484 existentials for a merge that could never fire (19×/47×/31×). Emitting only for
roles that appear in an `ObjectPropertyAssertion` removes all three (1.00× each).

Framed honestly as a correctness fix with **zero measured corpus benefit and zero measured
cost** — the same basis as its functional sibling — and explicitly *not* a corpus win. The
gate's forgone gain (`ore_ont_13859`) is recorded too, so the trade is not written down in
only one direction.

### Performance

Told tables are shared between the two conversion passes when the first is inert.
`ore_ont_3524` conversion 19,656 → 16,528 ms (1.19×), classify 22.20 → 19.19 s. Narrow by
construction.

## [0.4.22] — 2026-08-22

**No output-visible change.** Pure performance: no flag added, flipped or removed. Output
byte-identical across 1,780 completing ORE ontologies and every curated fixture.

### Fixed — `build_told_tables` was O(n²) in memset traffic

The told-subsumption closure runs a BFS per class and allocated a fresh `vec![false; n]`
**every iteration** — n allocations of n bytes, so the build cost O(n²) in *zeroing alone*
regardless of graph sparsity (~963 GB of memset on a 981,148-class ontology). `perf` on
`tbox-stats` (parse+convert, no reasoning) put **69.74%** of self-time in
`__memset_avx2_unaligned_erms`. Confirmed by FIT rather than inspection: `convert_ms / n²`
is constant to within 3.6% across six ontologies. Measured: conversion 5.0–6.2×, classify
330 → 176 s (1.87×).

## [0.4.21] — 2026-08-21

### Changed — two DKey seeding levers default ON (`=0` reverts)

Two O(k²) DKey seeding loops dominated conversion on data-property-heavy ontologies.
`RUSTDL_DKEY_STR_SIZE_INDEX` and `RUSTDL_DKEY_GROUP_SKIP` are now default ON; both are
**exact, not approximations**. `ore_ont_10929` (12 classes, 110,802 `DataPropertyAssertion`
over 60,323 distinct literals) spent 96 s of a 97.6 s run in conversion and now classifies
in 4.89 s; `ore_ont_15635` and `ore_ont_10517` likewise recover from DNF. DNF tail 143 → 140.

Gates: FP=0 net PASS (12 fixtures, every closure exact); corpus report + verdict gate PASS
(424 ontologies, 0 verdict flips, 0 lost); two-arm coverage over all 1,920 via two disjoint
frames (651 bearing: 0 `ok→DNF`, 0 answer changes; 1,269 non-bearing: 0 real differences);
suite 1685/0/78.

## [0.4.20] — 2026-08-20

**Packaging only — the reasoner is unchanged.** Protégé plugin loads again.

Cut from the **v0.4.19 tag** with the single plugin commit cherry-picked on top, *not* from
`main`: `main` carried ~70 unreleased commits and 13,829 insertions of reasoner work,
including a shipped default flip (`RUSTDL_PREP_DEADLINE` ON) and completeness-affecting
changes to realize/classify/justify. Releasing from `main` would have put all of that on
PyPI irreversibly behind a packaging fix. The complete diff against v0.4.19 is
`protege/pom.xml`, `Cargo.toml`, `Cargo.lock`, `CHANGELOG.md` and `docs/releases/v0.4.20.md`
— no `crates/**`.

## [0.4.19] — 2026-08-15

### Changed — two COUPLED defaults: `--pair-timeout-ms` 1000 → 5, and `RUSTDL_CLASSIFY_PROBE_ON_INCOMPLETE` OFF → ON

**Do not flip one without the other.** A 5 ms budget times out the per-class unsat probes,
each of which then defaults to SATISFIABLE (sound for subsumption) — which empties
`unsatisfiable_idxs`, the classify inconsistency detector's admission signal. Ship the budget
alone and `ore_ont_16372` reports `consistent=true` on an ontology Konclude, HermiT and
rustdl's own `consistent` all call inconsistent. The second flag restores it for +0.2 s.

Only `classify` moved; `disjoint`/`individuals`/`property-values` keep their 1000 ms
defaults, because the sweep measured classify and flipping the others would be unmeasured.

16 ORE recoveries, 0 regressions, −15.9% wall, FP=0.

## [0.4.18] — 2026-08-14

11 ORE recoveries, 0 regressions, −16% corpus wall, 0 unexplained output changes.

1,920-ontology two-arm sweep (v0.4.17 tag vs HEAD, 60 s cap, 1 thread, sequential, pins
verified distinguishable at 314 vs 188 pizza rows): `ok → dnf` **0**; `dnf → ok` **11**;
byte-identical output bodies 1,702 of 1,752 both-arm completers; differ only by permitted
removals 50; **unexplained differences 0**; total wall 3,655 → 3,068 s (−16.05%); max peak
RSS unchanged at 7.6 GB.

## [0.4.17] - 2026-08-10

### Fixed — `classify` reported `consistent: true` on inconsistent ontologies

Over all 1,920 ORE ontologies, `is_consistent` finds **43** inconsistent while
`classify` agreed on only 41, reporting `consistent = true` on **2** —
`ore_ont_16372` and `ore_ont_7610`. Konclude (`Ontology … is inconsistent`) and
HermiT (`InconsistentOntologyException`) call both inconsistent independently, as
does rustdl's own `is_consistent` in 0.09–0.36 s. A confidently wrong verdict is
worse than a slow one, so this is not an opt-in.

`classify`'s inconsistency detection consulted the saturator's `⊤`-unsat signal and
the `ABox` pre-check, but never the wedge-consistency route `is_consistent` uses.
`RUSTDL_CLASSIFY_CONSISTENCY_PROBE` (**default ON**, `=0` reverts) adds three
layers, cheapest first:

1. an asserted instance of an unsatisfiable class — exact and engine-free, reading a
   set classify has already computed (`abox_check`'s P1 tests the same rule, but
   against the *saturator closure*, which knows none of these classes are unsat);
2. the wedge consistency route;
3. one **bounded** `decide(⊤)`, mirroring `is_consistent`'s fall-through after a
   wedge `Stalled`.

**A gate makes it affordable.** Running a consistency check unconditionally on the
classify path costs a mean of **5.1 s** on consistent ontologies (60 sampled, 16
over 1 s, max 30 s) — a documented dead-end. But an inconsistent KB makes `⊤` unsat
and therefore *every* class unsat, so **zero unsatisfiable classes implies
consistent**. Measured, that admits ~1.6% of ontologies.

**A second gate on the unsat FRACTION** (`RUSTDL_CLASSIFY_PROBE_MIN_FRAC_PERMILLE`,
default `2` = 0.2‰… i.e. 0.2%) was forced by a sweep. The `≥1 unsat` gate alone
admits a huge `ABox`-bearing ontology on the strength of one unsatisfiable class,
while the probe's cost scales with the `ABox`:

| ontology | classes | unsat | `ABox` | fraction | |
|---|---|---|---|---|---|
| `ore_ont_14881` | 20,485 | 1 | 98,536 | 0.005% | harmed |
| `ore_ont_1966` | 20,514 | 13 | 84,424 | 0.063% | harmed |
| `ore_ont_16372` | 744 | 3 | 108 | **0.403%** | must reach |
| `ore_ont_7610` | 91 | 91 | 0 | **100%** | must reach |

The threshold sits in that measured ~6× gap. The rationale is semantic, not
curve-fitting; and it must stay **low**, because `16372` is genuinely inconsistent at
only 0.403% — classify's own per-class unsat detection being incomplete.

### Changed — `RUSTDL_FIXPOINT_DEADLINE` now defaults ON

Shipped OFF in v0.4.16 as a documented NO-GO: both gates passed (ΔMISSED = +0; a
1,920-ontology sweep with 0 recoveries, 0 regressions, +0.5% wall) but it was
corpus-**neutral**, so there was no reason to pay for it. What changed is not the
measurement but the arrival of a caller that needs its budget honoured. With it off,
the new probe overshoots a 100 ms budget by **66–80 s** on `ore_ont_1966`; with it
on, the same probe costs **0.4–1.0 s at any budget**.

The overshoot was localised by stack-sampling, which showed
`owl_dl_tableau::hyper::*` — the **wedge**, correcting an earlier attribution to
`decide_with_deadline` on the main tableau.

### Result

| | |
|---|---|
| wrong answers fixed | **2 of 2**, both matching Konclude **and** HermiT |
| corpus regressions | **0** over 1,920 ontologies |
| FP=0 net | clean, zero `FP>0` / `MISSED>0`, all closures exact |
| workspace | 1,605 pass / 0 fail |

The combined-defaults sweep read `1750 ok / 168 dnf` vs `1749 / 169`, i.e. a nominal
`+1 recovery` and eight slowdowns. **Every one is contention** — the sweep runs
`JOBS=4`, and re-measuring on a quiet host collapses all of them (`ore_ont_13071`
33.89→52.73 s in the sweep, **20.61→20.68 s** re-measured; the "recovered"
`ore_ont_15491` completes in **both** arms at ~40 s). The change is
**outcome-neutral**, not net-positive, and the `+1` must not be quoted as a win.

### Known limitations

* `solve_at_most` in the wedge has **no deadline check at all** — the same defect
  class, not pursued because nothing measured reaches it. The `FIXPOINT_DEADLINE`
  history is the argument for waiting: a bound with no caller that needs it measures
  as a NO-GO.
* Two mechanisms were built and discarded on measurement before the shipped one:
  verifying every asserted-instance class through the main tableau (`k` **unbounded**
  probes — 58 on `wine` — which ran the FP=0 net 8h47m at 3162% CPU without
  finishing), and a flat 1000 ms probe budget (4 ontologies `ok → dnf`).


### Fixed — classify regression from the v0.4.8 inconsistency pre-check

`RUSTDL_CLASSIFY_INCONSISTENCY` (default ON since v0.4.8) puts an **unbounded**
consequence-based fixpoint over named individuals in front of every classify. On ORE
ontologies with very large `ABox`es that fixpoint costs more than the classify it
precedes. A full-corpus before/after sweep (v0.4.6 vs `main`, 1,920 ontologies, 60 s
cap, single-thread) found **four ontologies that went from `ok` to `dnf`**, and
bisected all four to that one flag.

The `ABox`-saturation half now runs under a wall-clock budget **on the classify path
only** (`RUSTDL_CLASSIFY_INCONSISTENCY_MS`, **default 3000**, `0` = unbounded).
`is_consistent` / `realize` / `materialize_*` / `diagnose` are untouched — for them
the pre-check *is* the point of the call.

| ontology | v0.4.6 | `main` (v0.4.10) | this fix |
|---|---|---|---|
| `ore_ont_10838` | 4.86 s | **DNF @60 s** | 5.43 s |
| `ore_ont_15846` | 21.73 s | **DNF @60 s** | 7.78 s |
| `ore_ont_16315` | 4.42 s | **DNF @60 s** | 4.34 s |
| `ore_ont_3087` | 4.80 s | **DNF @60 s** | 4.98 s |

**Bounding is safe by the pre-check's own contract**: it is a sound
UNDER-approximation — a clash proves inconsistency, but *no clash yields no verdict
and the caller proceeds exactly as before*. A timeout therefore returns the
no-verdict answer every caller already handles; it can never manufacture an
inconsistency. The abandoned run also drops its partial `edges` / `derived_same` so
a half-saturated closure cannot be mistaken for the fixpoint one. The clock is
sampled every 4096 worklist pops / chain steps, and a `None` deadline reads it zero
times, so the unbounded callers keep their exact previous code path.

**The default is 3000 ms because "a few hundred ms" was falsified by measurement.**
On `family.ofn` — the ontology this pre-check exists for — the `ABox` saturation
itself takes **~2.0 s** on the reference host (classify 2.67 s with the pre-check vs
0.67 s without: 506 individuals, but a 267k-edge role-chain closure). A
few-hundred-ms budget would silently break exactly the detection the flag was added
for. At 3000 ms the tax on a pathological `ABox` is ~3.0–3.5 s and `family` keeps
~1.5× headroom. Gates: `classify --json family.ofn` output **byte-identical** to
pre-change `main`; `{A ⊑ ⊥, B ⊑ ⊥}` still `consistent: true` (all-classes-unsat is
NOT inconsistency); `rustdl consistent family.ofn` unchanged at 2.63 s.

**Sabotage record — 8 sabotages, 5 caught, 3 survivors** (each run strictly
serially against `classify_inconsistency_budget.rs`; survivors reported because a
test written to guard X often does not guard X):

| # | sabotage | result |
|---|---|---|
| 1 | delete the two **worklist-drain** probes | first run **SURVIVED 8/8** → drove two new single-drain fixtures (`type_ladder` / `role_ladder`) → then **caught, 2 fail** |
| 2 | delete the two **role-chain** probes | **SURVIVED 10/10** |
| 3 | timeout returns `clash: true` | caught, 2 fail |
| 4 | timeout publishes the partial `edges` | caught, 1 fail |
| 5 | budget wired into `abox_saturation_inconsistent` (the unbounded wrapper) | **SURVIVED twice** (cheap and slow fixtures) |
| 6 | budget wired into `saturate_abox_consistency` (the unbounded saturator entry) | caught, 1 fail |
| 7 | shipped default slashed 3000 → 1 ms | **SURVIVED twice** |
| 8 | sampler `Deadline::hit` never fires | caught, 2 fail |

The three survivors are **latent, not absent**, and each has a diagnosis recorded
in the test file: (2) the chain probe fires per *outer* chain edge, and every
fixture here grows its closure across iterations, so the per-iteration probe cuts
first — a fixture whose single chain pass exceeds 4096 outer edges would be needed;
(5) `is_consistent` has a complete tableau fallback, so a leak is invisible on any
fixture the tableau can also solve — the known exception is `family.ofn` itself,
which would hang rather than fail; (7) **no in-tree canary pins the 3000 ms
number** — every cheap synthetic ABox clash is also caught by an unbudgeted route
(the slow one still reports `consistent: false` under both
`RUSTDL_CLASSIFY_INCONSISTENCY=0` and `RUSTDL_ABOX_CHECK=0`). The default is
carried by the release-CLI `family.ofn` measurement above; re-measure `family`
before changing it. Sabotage 6 is the one with teeth for leaks, because
`materialize_object_property_assertions` publishes the closure itself.

Canaries: `crates/owl-dl-reasoner/tests/classify_inconsistency_budget.rs` (12,
negatives first). The pre-existing `family_classify_agrees_with_is_consistent` now
pins the budget to `0` — `family` needs more than any sane default in the
unoptimized test profile, so under the default that canary would measure the host;
the profile-independent replacement is
`default_budget_still_detects_small_abox_inconsistency`, a small functional-role
`ABox` clash detected under the shipped default.

## [0.4.16] — 2026-08-07

### Changed — `RUSTDL_HYPER_MATCH_DEADLINE` default ON (`=0` reverts)

Shipped OFF in v0.4.15 on the strength of a wall regression **that turned out to be a
measurement artifact**. Re-measured, it flips.

**What it repairs is a contract violation, not a performance number.**
`HyperEngine::solve` checked its deadline only at *function entry* — the sole runtime
deadline check in the engine — so a frame whose work stayed inside `enumerate_matches`
never re-consulted it. Consequence: **`--pair-timeout-ms` and `--global-timeout-ms` were
silently unenforceable on that path.** On `ore_ont_16056` (309 classes) two
`classify_labels` calls ran **~17 s each against a 1 ms budget**, and `label_cache_build`
was invariant (±0.3%) across ten configurations because nothing could stop it. At the new
default that phase is **112 ms** versus **110,821 ms** at `=0`.

**Evidence for the flip** — matched arms of one pinned binary (sha `74180aca60d1bd8f`):

| | flag OFF | flag ON |
|---|---:|---:|
| MISSED (400-ontology net) | 5,194 | **5,194** |
| FP | 0 | **0** |
| onts with MISSED | 59 | 59 |
| `arm_no_closure` | 4 | 4 |

**ΔMISSED = +0, FP = 0.** The 4 `arm_no_closure` drops occur in **both** arms, so they are
not attributable to the flag — they were an artifact of comparing against the older
**v0.4.13** baseline, which bundles every change since (including domain absorption going
default ON). The 1,920-ontology sweep separately showed **0 answer changes** across 1,747
both-arm completers.

**The v0.4.15 note claiming "+40%/+47% wall on two completers" is WITHDRAWN.** Those were
single runs taken under load. Clean min-of-3 on an idle host: `ore_ont_15491` 62.8 → **62.0 s**,
`ore_ont_5617` 67.9 → 68.1 s, `ore_ont_14351` 57.9 → **57.3 s** — neutral to marginally
faster. The explanation offered for the phantom slowdown (that truncation starves the label
cache) is also refuted: label-heuristic prune rates are **identical** between arms
(13,469,242 and 16,428,289, `misses=0` both). The three sweep `ok → dnf` rows were
cap-boundary artifacts — all three complete at 57–68 s against a 60 s cap with identical
output.

**Soundness.** Truncating match enumeration derives *fewer* facts, so the failure mode is a
MISS, never a false positive — and `horn_fixpoint` converts the truncation flag into
`Stalled` **before** it can return `Sat`, which is what stops a truncated enumeration
surfacing as a trusted `Sat` (FP-safe but silently incomplete). `Unsat` is still returned
first, so a clash found before truncation remains a real clash.

**Still open, unchanged by this release:** `label_cache_build` has a per-class bound and no
*aggregate* bound, so the default per-class budget (`clamp(n × per_pair, …)`) can still be
30 s × n classes. This flag makes a budget *effective*; it does not make the default budget
*sane*. See `docs/known-limitations/label-cache-build-unbounded.md`.

### Gates

FP=0 net at the new defaults: **13 VERIFIED, zero `FP>0`/`MISSED>0`**. **1,590 tests pass**;
`fmt` and `clippy -D warnings` clean. New canary
`crates/owl-dl-tableau/tests/match_deadline_default.rs` pins all four rows of the default;
sabotaging the flip fails exactly the two discriminating rows (unset, empty).

## [0.4.15] — 2026-08-07

**One default change, two sound opt-ins that measurement declined to flip, and a materially
corrected record.** The headline is `RUSTDL_DOMAIN_ABSORPTION`; the more useful output may be the
four retractions.

### Changed — `RUSTDL_DOMAIN_ABSORPTION` default ON (`=0` reverts)

Absorbs domain residuals into triggered role rules. Full 1,920-ontology two-arm sweep, 60 s cap,
single-thread, arms sequential, per-arm wrapper scripts recorded in each record's provenance:

| | OFF | ON |
|---|---:|---:|
| ok | 1,751 | **1,753** |
| dnf | 168 | **166** |

Three recoveries — `ore_ont_16372` 60 s → **8.36 s**, `6132` → 32.46 s, `9899` → 32.86 s, all
peer-solvable — with **0 answer changes across all 1,750 both-arm completers** and a median wall
delta of **+0.000 s**. FP=0 net: 11 VERIFIED, closures exact.

**It also closed the completion-graph half of issue #35 v4.** The load-bearing gate
`issue35_v4_completion_graph_is_bounded` had been `#[ignore]`d *for failing* since 2026-07-23; it
is now live and passing. With the node cap off, `=0` does not terminate (killed at 300 s) and the
new default passes in **0.00 s**. This is causal: v4's root cause is `ObjectPropertyDomain(r,A)`
absorbing to an **untriggered** residual, and domain absorption is precisely the pass that makes
it triggered. The 2026-07-23 conclusion that this needed "a nominal-aware-blocking / NN-rule
redesign" was **wrong about the required mechanism** — a pass that already existed, behind a
flag, sufficed. `RUSTDL_NOMINAL_FIRST` remains falsified and OFF.

**Known cost, recorded rather than buried** (all with byte-identical output, re-verified serially
at min-of-3): `ore_ont_7011` 5.05 → 17.53 s (3.5×), `ore_ont_13545` 5.35 → 15.47 s (2.9×), and
`ore_ont_14351` crossing a 60 s cap (59.96 → 61.47 s). Net **+2 completions at a 60 s budget**,
+3 above ~62 s.

### Added — `RUSTDL_INVERSE_PAIR_FUNC` (default **OFF**)

Derives functionality across a declared inverse pair (`Functional(R)` ⟹ `InverseFunctional(S)`
and the three symmetric cases) and materialises the entailed inverse `ABox` edge where the
partner is functional. Closes a genuine **wrong-verdict** defect found by delta-debugging
`ore_ont_4141` from 67,143 axioms to a **7-axiom core**: a 5-axiom `ABox` that Konclude and
HermiT both call inconsistent was reported `consistent`.
See `docs/known-limitations/inverse-pair-functionality-not-derived.md`.

**Stays OFF:** a three-arm sweep found one real `ok → dnf` (`ore_ont_16372`, 8.28 s → dnf,
reproduced serially). It also has **no corpus-level completeness gain** — the +17-pair oracle
parity on `ore_ont_13859` measured on 2026-08-06 was lost when the derivation was reordered to
run after `derive_functional_max_cardinality` (which repaired 3 of 4 earlier regressions). That
trade was made without measuring the benefit side; recovering it by emitting the enforcement GCI
*selectively* is the recorded follow-up.

### Added — `RUSTDL_HYPER_MATCH_DEADLINE` (default **OFF**)

`HyperEngine::solve` checked its deadline **only at entry** — the sole runtime deadline check in
the engine — so a frame whose work stayed inside `enumerate_matches` never re-consulted it. On
`ore_ont_16056` (309 classes) `label_cache_build` was ~34 s and **invariant across ten
configurations**; two `classify_labels` calls ran ~17 s each against a **1 ms** budget. With the
flag on that phase falls to **102 ms** (~800×) and the ontology classifies in 16.9 s.
See `docs/known-limitations/label-cache-build-unbounded.md`.

`horn_fixpoint` converts the truncation flag into `Stalled` **before** it can return `Sat` — the
load-bearing line, without which a truncated enumeration would be FP-safe but *silently
incomplete*.

**Stays OFF:** it recovers **1 of 12** cluster members (predicted 3–8), needs non-default budgets
to do so, and adds **+40%/+47%** wall on two completers.

### Added — diagnostics

`residual-absorbability` gains a guard-manufacturable predicate (plus a 1,920-ontology census).
CI now runs `owl-dl-py`'s Rust unit tests, which previously had **zero** coverage: `ci.yml`
excludes the crate and `pytest` only exercises the Python surface.

### Fixed — the record

Four of the project's own claims were withdrawn on evidence:

- **The KM soundness comparison.** "KM 10-ontology FP / ~1795 spurious pairs" is retracted: KM
  v0.2.5 is **FP=0 on every cited ontology testable**, and **73% of the figure was a
  `⊤`-equivalence convention artifact** (Konclude collapses `X ⊑ TopEquivClass` into
  `EquivalentClasses(Thing, C)`; the old analysis normalised only the `⊥` side). Version-independent,
  so it was never sound methodology. rustdl's own FP=0 record is unaffected.
- **Defect 7** (`Instant::now()` batching) is refuted — the 11.28% belonged to an
  already-fixed loop in `owl-dl-saturation`.
- **Konclude's mechanism**, corrected by reading its own absorbed-TBox dump: its `⇐` direction is
  **not** Horn; it carries the same 4-way disjunctive head, and differs by being demand-driven
  (all 47 absorbed rules have two guards; **zero** fire on a bare node).
- **`CLAUDE.md`'s "dead code" label** on `label_cache_timeout_ms` — it is live and load-bearing,
  and that label would have deterred the investigation that found the deadline defect.

The DNF tail was also re-triaged: **151 ontologies, 138 peer-solvable**, superseding the
257/242 figures, with HermiT's and KM's sets proven to be strict **subsets** of Konclude's.

### Gates

FP=0 net at pure defaults: **13 VERIFIED, zero `FP>0`/`MISSED>0`**, every reference closure exact
(galen 27997, notgalen 32739, sio 8904, ore-10908 6001, pizza 499, alehif 247, ro 158,
ore-15672 142, sulo 51, bibtex 16). **1,586 tests pass**; `fmt` and `clippy -D warnings` clean.

## [0.4.14] — 2026-08-04

**Adaptive early-abandon in the main tableau, default ON** — plus the measurement capability that
made it decidable. `RUSTDL_TABLEAU_EARLY_ABANDON=0` reverts.

### The lever, and why it was blocked until now

`MAX_SEARCH_DEPTH = 256` binds on **27 of the 33** ontologies that reach the main tableau, with zero
headroom on every one. Lowering it recovers DNFs and gives large speedups — but **loses pairs** (4 of
162 on `ore_ont_10019`), and iterative deepening was already **refuted** here: at depth 8 versus 256
the speedup cases show `tableau=0` and identical rows, because the entire gain is on probes that
reach **no verdict at either depth**. The win is *giving up sooner*, and deepening is defined not to.

So the right shape is an adaptive early-abandon — a **completeness/performance trade**, which this
project had **no way to price**. Every gate here is FP-shaped (`run-soundness-diff.sh`) or
outcome-shaped (a sweep counts `dnf → ok`). Nothing measured *entailments lost across the corpus*.

### Added — a corpus-scale MISSED net (`owl-reasoner-harness`)

Per-ontology MISSED against a **Konclude ∪ HermiT** oracle over a 400-ontology seeded, stratified
population (**189, or 47%, exercise a per-pair search**), with a committed v0.4.13 baseline of
**MISSED = 5,198** over 60 of 393 scored and **FP = 0 on all 393** against a 14.0M-pair union.
Where the two peers disagree the ontology is **excluded, not adjudicated** — a contested oracle is
not an oracle (1 case: `ore_ont_15682`, Konclude under-reporting, the third instance of that
pattern). A later arm costs **~10 minutes**.

**Its sensitivity is proven, not assumed.** A prediction was committed *before* the validating arm
ran: a 1 ms per-pair budget must give ΔMISSED > 0, concentrated in search-exercised rows, FP still 0.
Result: **+80 pairs over 13 ontologies, 13/13 search-exercised, 0 losses in the 140 fast-path rows,
FP 0** — direction, magnitude and location all as predicted. A net that reports zero for everything
is indistinguishable from a broken one.

Selection note worth keeping: `tableau > 0` would have been the **wrong** stratifying predicate — it
holds on **2 of 546** completers, because the label heuristic prunes 96–100%. The binding counter is
`label … pass_through > 0`. Choosing the intuitive proxy would have produced a net vacuous for its
primary purpose.

### The trade, priced

| | |
|---|---|
| **ΔMISSED vs the 5,198 baseline** | **0** (0 ontologies lost pairs, 0 gained) |
| FP | **0**; 400/400 closures byte-identical |
| corpus sweep, 1,920 ontologies, two arms | **6 recoveries, 0 regressions, 14 faster, 0 slower, −5.5% aggregate** |

Recoveries: `ore_ont_3281`, `3250`, `904`, `7204`, `9800`, `14351`. Speedups include `ore_ont_13545`
46.31 → 11.88 s and `ore_ont_2826` 7.31 → 4.85 s, both with **identical closures**. The new closures
are FP=0 **and** MISSED=0 against both Konclude and HermiT.

**Both gates were required.** The corpus sweep is not redundant with the MISSED net: the net's frame
is drawn from **completers** and structurally cannot observe an `ok → dnf` in the DNF tail — which is
exactly the failure mode a 12-ontology benchmark missed in v0.4.8, taking four ontologies from ~5 s
to DNF.

### Design notes

The criterion abandons a probe once it has bottomed out at `MAX_SEARCH_DEPTH` **32 times in total**,
latched, returning `Ok(None)` exactly like a deadline cut or `NodeCap` — so it can only **suppress**
an `Unsat`, never manufacture one. A bottom-out means the frame above cannot return
`Unsat(combined)`, and "needs more depth" is already refuted (`ore_ont_10019` wants 459–460 and still
DNFs at cap 2048).

**The obvious criterion was built first and refuted by its own calibration.** An `is_diverging`-style
run of cap hits reset by progress fails because the doomed probes are locally *productive* throughout
— `ore_ont_2826` makes 229 definite decisions in 1,074 trials with a longest run of **2**.

`ore_ont_3281` is why this is adaptive rather than a retuned constant: it recovers here
(DNF → 20.1 s) and is the ontology a *fixed lower* cap makes two orders of magnitude **worse**.

Sabotage: 10 run, 8 caught, **2 survivors recorded as uncaught** rather than explained away; two
earlier survivors forced new canaries, one catching the criterion being silently reverted to the
refuted form. Two fixture traps were found by the controls (the `⊔`-rule literal prune and
`ConceptPool::or` flattening each made the naive fixture depth-free).

### Gates

FP=0 net **11 VERIFIED, closures exact**; **1,565 tests**; fmt and clippy clean.

## [0.4.13] — 2026-08-03

Two correctness levers taken off the shelf, one fragile constant made adaptive, and a
well-evidenced NO-GO. FP=0 net 11 VERIFIED closures exact; 1,541 tests.

### Enabled — two DKey levers that were built, gated, and dormant

Both were finished work waiting only on a volume scan, and the scan (1,920 ontologies × 4 arms,
7,680 runs) says the cost is nil:

- **`RUSTDL_DKEY_EMIT_ORDER`** — fixes a **live, non-monotonic** defect: `∀p.[0,5] ⊓ ∃p.{9}` is
  unsatisfiable alone, but adding an *unrelated* property that merely mentions the same keys made
  it satisfiable again. Adding an axiom must never remove an entailment.
- **`RUSTDL_DKEY_ONEOF_SEED`** — the sixth D10-class bug (a gate certifies completeness while the
  engine drops the axiom).

Corpus-wide delta: **+1 concept rule and +1 told-disjoint pair**, in one ontology
(`ore_ont_9303`). Zero over the growth threshold; per-arm conversion timeouts 7/7/7/7 with an
**identical stem set**, so zero flag-induced. `ore_ont_5368` — the DKey discriminator — reads
**18,620,251 in all four arms** (`ore_ont_9347` is reported but never judged on: it reads 113
under both a correct gate and a no-op build). The single mover's verdict is confirmed
independently by **Konclude** and **HermiT**.

**Honest scope:** `ONEOF_SEED` moving *nothing* corpus-wide means the corpus shows the flip is
**free**, not that it is **right** — the numeric `DataOneOf` pattern is absent from ORE. The FP=0
net is non-regression only here, by `datatype_value_membership.rs`'s own admission.

### Fixed — the inconsistency pre-check budget was one constant serving two conflicting needs

The v0.4.11 budget was measured at **~13% headroom**, not the ~50% previously recorded. (That
figure was a **confounded subtraction** — detecting the inconsistency short-circuits the rest of
classify, so `with − without` understates the pre-check. Swept directly, `family.ofn`'s detection
flips between **2600 and 2700 ms** against a 3000 ms default.) A host 15% slower silently lost the
detection v0.4.11 shipped to provide. Raising the constant would have reintroduced the
four-ontology DNF regression the budget exists to prevent.

**Both size models were wrong, including the one this release's author proposed.** ABox size does
not predict cost in *either* direction — `ore_ont_4510` has 114,957 `ObjectPropertyAssertion` and
costs **136 ms**; `family` has 1,337 and costs **2,585 ms**; `ore_ont_6233` has 176,043
`ClassAssertion` and costs 17 ms. A global Spearman correlation would also have misled, preferring
`class_assertions` (+0.863) because it is dominated by sub-millisecond ontologies while the
decision is entirely about the tail.

What tracks the tail is `work_proxy = OPA × max(chain + transitive roles, 1)` — the only separator
with a mechanism (closure growth). Rule: `work_proxy ≤ 300_000` gets **12_000 ms**, else **3_000
ms**, with the threshold inside a **measured empty 40× gap** (`family` 50,806; cheapest expensive
case 2,047,210) and biased low. The stingy branch is bit-identical to the old flat default, so the
rule **can only ever raise a budget** — which is why no corpus sweep was required.

`family`'s headroom: **1.16× → 4.6×**, wall unchanged (2.70 → 2.71 s). The four v0.4.11 regressions
stay byte-identical (5.43 / 8.24 / 4.39 / 4.90 s). 18-ontology ABox spot-check outcome-identical,
worst case +9.6% (0.98 s).

Two further premises were refuted during the work: "edge multiplication is necessary for expense"
(held at 409 ontologies, broke at 1,137 — `ore_ont_5368` performs **zero** type/edge additions and
still costs 5,936 ms, via a second driver: the per-axiom pre-indexing prelude), and the reflex to
gate on axiom count (the prelude runs **before** the first deadline probe, so its cost is
budget-independent and gating would have made those cases strictly worse). **Honest residual,
pre-existing and unchanged: nothing bounds the prelude.**

### NO-GO — iterative deepening does not transplant to the main tableau

`RUSTDL_TABLEAU_ITERATIVE_DEEPENING`, shipped **default OFF** as a documented negative result.

v0.4.12 fixed the *wedge's* fixed depth cap this way. A constant audit then found
`MAX_SEARCH_DEPTH = 256` in the main tableau binding on **27 of the 33** ontologies that reach the
tableau, with depth 8 recovering 3 DNFs and making 2 completers **~14× faster with identical rows**.
The transplant looked obvious. **It is refuted, and the reason is the mechanism, not the code:** at
depth 8 versus 256 those cases show `tableau=0`, *identical* timed-out-pair counts, and identical
rows — the entire 14.7× is `unsat_probe` time (30,014 → 562 ms) on probes that reach **no verdict
at either depth**. The audit's win is **giving up sooner**; deepening is defined not to, and must
re-run every undecided probe at ≥256.

Measured: **0 of 3 DNFs recovered, 0 of 2 speedups reproduced.** The positive control is what makes
that trustworthy — 44 and 7 probes entered with **`shallow_decided = 0`**, so the code is live and
simply decides nothing. Superset check 26/26 byte-identical over a **census** of all 1,920
ontologies (the driver is reachable on 26, decides on 3) rather than an inert random sample.

**No sweep queued**, deliberately: a sweep bounds population risk when instance evidence is good,
and here the result is a null on its own addressable set. What the data supports instead is an
adaptive **early-abandon** — a *completeness* trade (a lower cap loses 4 of 162 pairs on
`ore_ont_10019`, including `KetoneGroup ⊑ CarbonylGroup`) that must be gated on a MISSED net rather
than a wall measurement.

### Also

- **Five constants closed by the audit**: `FIXPOINT_ITERS` (the prior "structurally true"
  reading **refuted** — it *does* bind on 11/368, and halving it breaks a healthy ontology, so it
  is correctly sized), `DIV_WINDOW` (null — disabling rescues nothing it cuts), `RUSTDL_MAX_NODES`
  (does not bind), `ID_SHALLOW_BUDGET_DIVISOR` (flat over 16×), and `label_cache_timeout_ms`
  (**dead code, zero callers**).
- **Logged, not fixed:** `MAX_BODY_VARS = 8` may be a silent-MISS source — `ore_ont_10140` needs
  12, and raising it *adds* entailments, so it is asymmetric and needs an oracle.
- Doc drift fixed: `dkey_post_nnf_enabled`'s header claimed "Default OFF" while the code has been
  default-ON since 0.4.8.

## [0.4.12] — 2026-08-02

**Iterative deepening for the wedge search, default ON.** `HYPER_WEDGE_DEPTH = 256` was a fixed
constant, and a fixed constant is wrong in both directions at once.

**Curated `wine` now classifies by default in 73.9 s.** It previously did not finish — and the
project's own record closed that case as needing a nominal re-architecture, *"no cheap entry,
DON'T reopen w/o new evidence."* This is that evidence, and it came from the depth schedule
without touching nominals at all.

### The defect

| | `ore_ont_10407` | `ore_ont_2182` |
|---|---|---|
| genuine proof depth | **319** — 256 too LOW | **≤7** — 256 is 36× too HIGH |
| at a better depth | 512 → 10.0 s, `stalled=0` | 8 → 1.01 s, *more* subsumptions than 256 gave |
| cost of the wrong cap | **4.4× more work than completing** — a capped branch cannot conclude, so the search re-descends through sibling disjuncts | 2,357 stalled pairs |

**FP-safe by construction:** a depth cap can only *suppress* an `Unsat`, never manufacture one,
so deepening only ever adds entailments.

### Measured, ORE-wide (1,920 ontologies, two sequential arms, 60 s cap, single-thread)

| | |
|---|---|
| recoveries (`dnf` → `ok`) | **16** |
| regressions (`ok` → `dnf`) | **0** |
| materially faster / slower (>25% and >2 s) | **12 / 0** |
| aggregate wall over 1,730 both-completing | −2.1% |
| closure losses | **0** (superset verified on the fixed build, 26 ontologies) |

**Budgeted runs improve most**, because the shallow level *decides* rather than re-works: on
`wine` at `--pair-timeout-ms 25`, **108.8 s → 4.60 s** with identical subsumptions. At a 5 ms
budget the OFF arm has 3,340 pairs burning their full budget then stalling; the ON arm has 3,454
resolved at depth 8 in the **0 ms** bucket.

### A regression caught, and the fix it forced

The first corpus sweep found **one** `ok → dnf` — `ore_ont_13991`, 3,119 classes, 32.79 s → DNF.
A rule fixed *before* the numbers blocks a flip on any such transition, so the default stayed OFF
until it was understood. Cause, confirmed by dose–response rather than arithmetic: the shallow
budget was a **per-pair constant**, so its cost scaled with the pair count — quadratic in classes.
At 56,760 pairs, 5 ms each is 284 s of pure tax. (5 ms → DNF; 1 ms → completes at 90.31 s, an
overhead of 57.5 s against a predicted 57 s.)

`RUSTDL_ID_SHALLOW_WASTE_MS` (default 1000, `0` reverts) now budgets **wall wasted by shallow
phases that did not decide** — metering the harm in its own units. The obvious alternative, a
consecutive-miss counter, was implemented and **refuted by measurement**: `ore_ont_13991`'s
shallow phase *does* decide 84 pairs while missing 200, so interleaved successes keep resetting
it. Verified at the boundary — `WASTE_MS=0` reproduces the regression exactly.

### How it was found

Two independent root-cause investigations, each of which **refuted its own starting hypothesis**
before converging here. Cardinality: `ore_ont_10407` has **zero** `Max`/`Exact` axioms — 41 of its
"50 cardinality axioms" are `MinCardinality(0 R)` tautologies. Blocking: 81.82 s vs 81.96 s with
anywhere-blocking toggled, and double-blocking already firing on 74.5% of calls.

Also corrected: CLAUDE.md claimed nominal-tainted nodes are excluded from **both** blocking
predicates. Only `is_blocked_anywhere` excludes them; `is_blocked_ancestor` does not — and
classify uses ancestor-blocking by default, so the deferred issue-#35 v4 redesign never applied
to the classify path.

### Gates

FP=0 net **11 VERIFIED, closures exact**; 1,510 tests; fmt and clippy clean; sabotage 8/8.
`RUSTDL_ITERATIVE_DEEPENING=0` reverts.

## [0.4.11] — 2026-08-02

The release that a **full-corpus regression sweep** made possible — and the one it caught a
regression in. 1,920 ontologies measured v0.4.6 vs this tree, single-thread, 60 s cap:

| | |
|---|---|
| recoveries (`dnf` → `ok`) | **91** |
| regressions (`ok` → `dnf`) | **4 — all fixed below** |
| answer changes among completing ontologies | **0** |
| materially slower (>25% and >2 s) | **0** |
| peak-RSS growth >2× and >500 MB | **0** |

FP=0 net 11/11 VERIFIED, closures exact; 1479 tests pass.

### Fixed — a regression this project shipped in v0.4.8

`RUSTDL_CLASSIFY_INCONSISTENCY` was flipped to default ON after a cost benchmark over **12**
ABox-bearing ORE ontologies showed −1.5%, "a wash". Twelve was not enough. It put an
**unbounded** named-individual fixpoint in front of every classify, and on ontologies carrying
60k–110k ABox assertions that fixpoint dominates the entire run:

| ontology | v0.4.6 | v0.4.10 | **v0.4.11** |
|---|---|---|---|
| `ore_ont_10838` | 4.86 s | DNF @60 s | **6.43 s** |
| `ore_ont_15846` | 21.73 s | DNF @60 s | **8.24 s** |
| `ore_ont_16315` | 4.42 s | DNF @60 s | **4.35 s** |
| `ore_ont_3087` | 4.80 s | DNF @60 s | **5.01 s** |

Now bounded by `RUSTDL_CLASSIFY_INCONSISTENCY_MS` (**default 3000**, `0` = unbounded), on the
**classify path only** — `is_consistent`, `realize`, `materialize_*` and `diagnose` keep the
unbounded pre-check, because for them it *is* the point of the call. Safe by the pre-check's own
contract: it is a sound under-approximation, so a clash proves inconsistency while no clash
yields no verdict and the caller proceeds exactly as before. A timeout costs at most the
detection, never correctness. The motivating fix is intact — `classify --json family.ofn` still
reports `consistent: false` with 58 unsatisfiable classes and still agrees with `rustdl consistent`.

**The 3000 ms default was measured, not guessed** — and the guess was wrong. "A few hundred ms"
was proposed and falsified: `family.ofn`'s ABox saturation alone takes **~2.0 s** (506
individuals, a 267k-edge role-chain closure), so a sub-2.5 s budget would have silently
re-broken the very detection the flag exists for — a fix quietly reintroducing the bug it repairs.

### Added — `--global-timeout-ms` now bounds preparation (`RUSTDL_PREP_DEADLINE`, default OFF)

`saturate()` and `from_internal()` ran before any deadline check, so the global timeout bounded
only the *search*. Under a **1 ms** budget, 77 of 252 DNF ontologies still burned ≥10 s and 26
never finished `from_internal` (`ore_ont_10926`: 84.9 s against a 1 ms promise). A caller asking
for a bounded classify got an unbounded one. `ore_ont_1028` at a 3000 ms budget: 9.38 s → 3.19 s,
flagged **incomplete** — an early abort degrades to the EL closure read-off and can never present
itself as complete. Known residual: `convert_ontology` and `collect_el_rules` remain uninterruptible.

### Fixed — the attribution banner was lying by ~1500×

`tier_walk_wall_ms` was a **residual subtraction**, so all unbudgeted prep was charged to the
tier walk: `ore_ont_1028` reported **8964 ms for a 6 ms walk**. This is the instrument that
falsified an earlier taxonomy of this corpus. Phases are now measured directly across nine line
items with the leftover explicitly named `unattributed_ms`, so a residual can never masquerade
as a phase again. The real cost is finally visible (`prepare=4486`, `saturate=2215`).

### Added — domain absorption (`RUSTDL_DOMAIN_ABSORPTION`, default OFF)

`(≥1 R) ⊑ C` is logically identical to `ObjectPropertyDomain(R, C)` but fell into
`residual_gcis` — a global disjunction on every node. Note `absorb.rs` lowers *every*
`ObjectPropertyDomain` that way too, so this was universal. Sound and completeness-preserving;
recovers 4 DNFs (`ore_ont_3281`: 28 residuals → 0, DNF@300 s → 11.4 s). Default OFF: it alters
the absorbed TBox of 1,030 of 1,913 pool ontologies without a wall check at that scale.

**Its motivating thesis was refuted and is documented as such** — see
`docs/2026-08-01-absorption-is-the-bottleneck.md`, which carries a retraction banner. Residual
count does *not* predict tractability: driving 54 ontologies to **zero** residuals recovered
**1**, while 77 that kept residuals recovered **3**, and per unit size the signal is
**AUC 0.480 — below chance**. Qualified-`∃` absorption is therefore a documented **NO-GO**.
The discriminator is `concept_rule_or` (AUC 0.849, holding 0.81–0.88 within every size band;
56% of completing ontologies have zero disjunctive concept rules against 15% of failing ones).

### Also

- Guarded the shipped per-pair amortizer's delta arithmetic, which a misdirected sabotage
  panicked on `ore_ont_10019` with no test catching it.
- **Unguarded, recorded:** sabotage showed nothing pins the `CLASSIFY_INCONSISTENCY_MS` value —
  slashing it to 1 ms passes every canary, because cheap synthetic clashes are also caught by
  unbudgeted routes. The substance of that fix is untested.

## [0.4.10] — 2026-08-01

Throughput release, and the first one chosen by a **pre-registered experiment** rather than by
a profile. `RUSTDL_CLASSIFY_LABELS_AMORTIZE`, **default ON** (`=0` reverts). FP=0 net 11/11
VERIFIED with exact closures; 1418 tests pass.

### The fix

`classify_labels` obtained a `HyperEngine` per **class**, full-rebuilding `ClauseIndexes` every
time: SP2.1/SP3 seed clauses are absent from `base_indexes` while `RUSTDL_SAT_SEED` defaults ON,
so v0.3.39's per-**pair** amortization never reached the label-cache build. The amortizer already
existed at `hyper.rs:1349/1167` and was simply unwired for this path.

Measured on the merged binary at a non-truncating `--pair-timeout-ms 1000`, **closures
byte-identical both ways**:

| ontology | OFF | ON | |
|---|---|---|---|
| `ore_ont_12698` | 100.46 s | **5.40 s** | −94.6%, 21,313 rows identical |
| `ore_ont_1508` | 202.79 s | **98.47 s** | −51.4%, 13,926 rows identical |

`label_cache_build` alone: 163.3 → 59.9 s and 95.7 → 2.05 s.

### Why it was adjudicated rather than simply built

Two independent reviewers reached **opposite verdicts** on this exact code. One reported it
CONFIRMED and DNF-scale; the other reported SUSPECTED and flagged its own measurement as
confounded — because `RUSTDL_SAT_SEED=0` removes the seed *clauses* as well as the rebuild, so
less work of every kind is done. That objection was correct, and it applied to **both** reviewers'
numbers.

So a third arm was built and the design, predictions and decision rule were committed *before*
running it (`docs/superpowers/specs/2026-08-01-clauseindex-per-class-adjudication.md`):

| arm | `ore_ont_1508` | `ore_ont_12698` |
|---|---|---|
| A stock | 197.83 s | 98.78 s |
| B `SAT_SEED=0` (the confounded arm) | 114.12 s | 49.80 s |
| **C seeds kept, index amortized** | **94.89 s** | **5.33 s** |

**Arm C beats arm B on both.** Keeping the clauses and removing only the rebuild is *better*
than removing both, so the cost was the rebuild. The methodological objection was right; the
substantive suspicion that "wiring the amortizer buys little" is refuted.

Method notes that make the number trustworthy: min-of-3 **interleaved** (drift over minutes is
comparable to the effect size); one probe at a time on an idle host; each binary pinned to a
uniquely named path and `sha256`-verified; and **arm C was proven to fire** via a marker with
both branches demonstrated able to print — 6 of 6 runs took the delta path, 0 fell back. A
4-row closure diff at a *truncating* budget was correctly diagnosed as budget noise, not an arm
effect: timed-out pairs vary 57–68 across runs of a single binary and the same 4 rows differ
*within* one flag setting.

### Scope

Phase 2 attribution of the 199 remaining DNF ontologies puts **123 of them (62%) in the
`after_prepared` phase — which is the label-cache build**, i.e. exactly this code. How many that
converts into completions is measured separately and is not claimed here.

### Also

- Empty-value semantics aligned with the seven other default-ON flags: only an explicit `=0`
  reverts. The prior assertion required an empty value to *disable*, which was right under
  default-OFF but would have let `VAR=$UNSET` silently revert a 52–95% improvement.
- **Recorded, not fixed:** a misdirected sabotage landed in the *shipped* per-pair amortizer and
  panicked on `ore_ont_10019` with no in-tree test catching it — an unclaimed coverage gap around
  live delta arithmetic.
- Sabotage of the new canaries: 4 run, 2 caught, **2 survived**, with both survivors and their
  reasons recorded in the canaries' doc comments — one of which stated a rationale the sabotage
  disproved and was corrected.

## [0.4.9] — 2026-08-01

**Soundness release. Fixes a false-positive subsumption present since at least v0.4.6.**
FP=0 is this project's absolute invariant and it was being violated. FP=0 net 11/11 VERIFIED,
closures exact; 1413 tests pass.

### Fixed — a FALSE POSITIVE across `xsd:float` / `xsd:double` (unflagged)

`parse_float_oneof` folded `xsd:float` and `xsd:double` into a single f64-keyed `fo:` DKey
bucket, so

```
EquivalentClasses(:AF DataSomeValuesFrom(:h DataOneOf("1.0"^^xsd:float)))
EquivalentClasses(:AD DataSomeValuesFrom(:h DataOneOf("1.0"^^xsd:double)))
```

were reported **equivalent**. They are not: the two datatypes have distinct value spaces.

**Reproduced independently before the fix was accepted.** rustdl emitted `equiv AD AF`;
Konclude declared both classes and reported **no** relation between them. The discriminating
control is what makes that conclusive — on a float-vs-**float** variant Konclude *does* report
mutual subsumption, so its silence on float-vs-double is a genuine non-entailment rather than
the under-reporting Konclude is documented to do elsewhere (`ore_ont_10407`, `ore_ont_9540`).
HermiT produced an empty output on this fixture and is **not** evidence here.

**Pre-existing, not a regression** — a pinned v0.4.6 binary reproduces it. It escaped the FP=0
net because the curated corpus is **inert** for the DKey area, exactly as
`datatype_value_membership.rs` warns: *"the corpus has NO such clash, so these canaries are the
ENTIRE safety net."* This is what that warning looks like when it comes true.

Fix: split into `fo:` (f32-rounded) and a new `dbo:` (f64) bucket. **Unflagged and on by
default** — a soundness fix is not opt-in. It is also a prerequisite: the seeding below would
be FP-unsound on `fo:` without it.

### Added — numeric `DataOneOf` bucket seeding (`RUSTDL_DKEY_ONEOF_SEED`, default ON since 2026-08-03)

The sixth D10-class bug: the five numeric `DataOneOf` DKey buckets were never collected into
`seed_dkey_subsumptions`, so they received no told `DKey ⊑ DKey` edges and no disjointness,
while `is_pure_el` still certified the saturator complete. Recovers 3 of the 5 oracle-confirmed
results (`F ⊑ D`, `D ⊑ E`, and the `∀p.DataOneOf(1,2) ⊓ ∃p.{3}` unsatisfiability). The other
two (`C ≡ F` in both directions) turned out to be **already held** — identical sets intern to
one DKey — and are reported as not-reproducible rather than claimed.

11 canaries; **7 sabotages, 7 caught, 0 survivors**. Konclude and HermiT agree exactly on both
fixtures. Both DKey discriminators unmoved at each flag setting (`ore_ont_9347` = 113,
`ore_ont_5368` = 18,620,251 — and `9347` alone cannot validate this area).

Shipped default OFF pending a cost measurement: the disjointness half is O(k²) per component,
the same shape that caused the v0.3.29 conversion DNFs.

**FLIPPED ON 2026-08-03** after that measurement — `rustdl tbox-stats` over all 1,920 ORE
ontologies in four arms, recording `concept_rules`, told-subsumer edges, told-disjoint pairs
AND conversion wall, with timeouts counted per arm. This flag moves **nothing**: zero
ontologies change any count, zero gain a conversion timeout, `ore_ont_5368` unmoved at
18,620,251. The numeric `DataOneOf` pattern does not occur in ORE at all, so the corpus shows
only that the flip is free; the evidence that it is right is the canaries plus a
Konclude ∪ HermiT adjudication of the ladder fixture (ON reproduces the oracle union exactly,
FP=0/MISSED=0; OFF misses three subsumptions). See `docs/2026-08-03-dkey-volume-scan.md`.

### Added — DKey disjointness emit ordering (`RUSTDL_DKEY_EMIT_ORDER`, default ON since 2026-08-03)

`seed_disjoint_bucket::try_emit` ran `emitted.insert(pair)` **before** the droppable test, so a
pair spanning two role components was permanently consumed by whichever component the
`BTreeMap` reached first — even when the *other* component was the one that could consume it.

**The defect is live at default settings and is NON-MONOTONIC:** `∀p.[0,5] ⊓ ∃p.{9}` is
unsatisfiable alone, but adding an *unrelated* property `q` that merely mentions the same two
keys makes it satisfiable again. Adding an axiom must never remove an entailment.

Resolves the previously unexplained anomaly where `RUSTDL_DKEY_MERGING_GATE=0` found *fewer*
entailments than the default, with no fourth mechanism. The one-line reordering was necessary
but not sufficient — the `RUSTDL_DKEY_SPLIT_STATS` counters were per-`(pair, component)` and
double-counted once declining stops spending a pair.

Shipped default OFF pending an ORE volume scan: this lever emits *more* axioms, so the risk is
both FP and volume re-inflation — precisely what the 2026-07-30 non-merging-component gate
exists to prevent.

**FLIPPED ON 2026-08-03.** The scan (1,920 ontologies × 4 arms) found **exactly one ontology
whose numbers move**: `ore_ont_9303`, `concept_rules` 8886 → 8887 and told-disjoint pairs
6669 → 6670 — a corpus-wide total of **+1 axiom**. No ontology over the >2× / >100k threshold,
none gained a conversion timeout, none >2× slower, `ore_ont_5368` unmoved. Because the risk
direction is a FALSE POSITIVE the mover was adjudicated, not just counted: its classify output
is byte-identical ON vs OFF, and its verdict (inconsistent, 726/726 unsat) is confirmed by
**both** Konclude (727/728 classes ≡ owl:Nothing) and HermiT (InconsistentOntologyException).
FP=0. See `docs/2026-08-03-dkey-volume-scan.md`. Sabotage reported as run: **3 of 4 caught, 1 survived** (ignoring the
collapse/broadcast split left all six canaries green, so they pin the split's FP-safety but not
its volume bound).

## [0.4.8] — 2026-08-01

Correctness release. Three wrong answers fixed, all flipped **default ON** (`=0` reverts
each). FP=0 soundness net **11/11 VERIFIED, closures exact**; workspace tests 1396 passed,
0 failed.

### Fixed — `classify` and `consistent` no longer contradict each other

`RUSTDL_CLASSIFY_INCONSISTENCY`. On `family.ofn` — which HermiT and Konclude both call
inconsistent in under a second — `classify --json` reported `"consistent": true` with
`"unsatisfiable": []`, while `rustdl consistent` on the **same file** reported
`inconsistent`. Two CLI surfaces disagreeing, and the classify answer was simply wrong.

The `top_is_unsat` test existed only in `classify_pure_el`, and `abox_saturation` was absent
from `classify.rs` entirely. The fix extracts `abox_saturation_inconsistent` so
`is_consistent` and `classify` share **one** function, and routes a positive verdict through
the existing A1 `classify_inconsistent` rather than adding a second mechanism.
Now: `consistent=false`, 58 unsatisfiable, agreeing with `rustdl consistent`.

**The soundness subtlety is respected and tested:** all-named-classes-unsatisfiable is *not*
inconsistency — `{A⊑⊥, B⊑⊥}` empties every named class yet has a non-empty domain and is
consistent. The test is that **⊤** is unsatisfiable. Verified: that ontology still reports
`consistent=true` with 2 unsatisfiable classes, and sabotaging the inference fails the test.

**Cost measured before flipping**, because the flag adds an ABox pass to the classify path:
over 12 ABox-bearing ORE ontologies, **−1.5% aggregate** (a wash). Six initially appeared to
change output; an **OFF-vs-OFF control reproduced the same diffs**, and with banner lines
stripped all six bodies were byte-identical — nondeterministic timing banners, not answers.

### Fixed — two D10-class bugs (gate certifies complete, engine drops the axiom)

Both were found independently by two reviewers. This is the shape that has shipped three
times here: the reasoner returns a wrong answer *and* reports `incomplete: false`, so the
user gets no signal.

- **`RUSTDL_EL_BOT_FILLER`** — `is_el_concept` admitted `Bot` as an ∃-filler while the
  lowering dropped the axiom, so `X ⊑ ∃r.⊥` was certified pure-EL-complete and reported
  satisfiable. Konclude and HermiT both say `X ≡ Nothing`. Fixed in the **saturator**, not by
  tightening the gate — tightening only relocates the MISS to the hybrid path, whereas the
  existing `directly_unsat` / `process_unsat` machinery derives it for free. Made **total**
  (a recursive predicate) rather than a `Bot` match arm, which would still have missed
  `∃r.∃s.⊥`.
- **`RUSTDL_DKEY_POST_NNF`** — `dkey_components` ran **pre-NNF**, so a `∀p.DKey` that only
  exists *after* NNF (from `¬∃q.¬DKey`, legal OWL 2 DL) marked neither `merge_inducing` nor
  collapse/broadcast and its disjointness pair was dropped. Konclude says `Negated ≡ Nothing`;
  rustdl said satisfiable under every flag. This was a **completeness regression** introduced
  by the 07-20/07-30 DKey gates, which *either gate alone* loses. Fixed by an NNF-aware scan
  rather than by moving the pass, because `NEG_TO_BOT_GCI` needs pre-NNF in the same function.

**Evidence discipline:** the curated corpus is inert for the DKey area by its own admission,
so the FP=0 net shows *non-regression* only — the canaries and Konclude ∪ HermiT adjudication
are what carry the DKey fix. Sabotage results are reported as run, not as hoped: 8 of 9 caught
for the Bot fix and 4 of 6 for the DKey fix, with the survivors explained in-code rather than
the tests overclaiming.

### Explained

The previously unexplained anomaly where `RUSTDL_DKEY_MERGING_GATE=0` found *fewer*
entailments than the default — "adding sound disjointness loses entailments" — is now
understood: `seed_disjoint_bucket::try_emit` runs `emitted.insert(pair)` **before** the
droppable test, so when a pair spans two components whichever the `BTreeMap` reaches first
consumes it permanently. The merging gate was accidentally masking this.

### Known, not fixed

That `emitted`-before-`droppable` ordering is a **third latent completeness defect** with a
one-line fix. Deliberately left out of this release to keep it a separate, separately-gated
change rather than muddying two correctness commits.

## [0.4.7] — 2026-08-01

Classification-throughput release, driven by the first peer-triaged
characterization of rustdl's did-not-finish tail. Two levers flip default ON;
two more ship default OFF. FP=0 soundness net **11/11 VERIFIED, closures exact**
(galen 27997, notgalen 32739, sio 8904, ore-10908 6001, wine 653, pizza 499,
alehif 247, ro 158, ore-15672 142, sulo 51, bibtex 16).

### Why this release exists

Of 1,920 ORE ontologies, rustdl fails to classify 257 within 120 s single-thread.
Given the same ontologies at the same cap, **Konclude classifies 242 of them (94%)
at a median wall of 3.47 s**; HermiT and KM each rescue none of the remaining 15.
Three independent reasoners failing exactly the same 15 is the strongest available
evidence that only ~6% of the tail is intrinsically hard — **the rest is rustdl's
gap.** That reverses the account carried in `CLAUDE.md`, which described this tail
as intrinsic SROIQ hardness with "no cheap entry"; the defensible version of that
claim is narrower — the mechanisms previously *investigated* were measured out, and
no peer had ever been asked. The rustdl side was re-validated uncontended (0 of a
seeded 20 complete sequentially), so 242 is measured, not inferred.
See `docs/benchmarks/2026-08-01-dnf257-characterization.md`.

### Added — default ON (`=0` reverts)

- **`RUSTDL_FAST_DIRECT_SUBSUMERS`** — `direct_subsumers` recomputed an O(k²)
  transitive reduction **per class, inside the output loop**. `ore_ont_10125`
  finished *classifying* in ~15 s and then spent **≥385 s emitting**:
  **DNF at 900 s → 14.70 s complete (>61×)**. Output is byte-identical including
  ascending order; an ordering sabotage is one of four canaries. No regression off
  the hot path (`ore_ont_9498`, 305 k classes: 12.81 → 12.85 s).
- **`RUSTDL_FRAGMENT_BARE_DECL`** — `is_el_axiom` / `is_saturator_axiom` fell
  through to `_ => false` for bare `SymmetricObjectProperty` and
  `InverseObjectProperties` **declarations**, so merely *naming* such a property
  refused the ontology the saturation fast path. **44 of the 257 now classify**
  (`# mode: pure EL`, median 1.87 s; `ore_ont_8470` 132.76 s → 0.53 s).
  A declaration is admitted **only when the role's edge set is provably unread** —
  no concept occurrence, no domain/range, not a chain part, no characteristic, no
  ABox assertion, and not below an observable role (closed to a fixpoint).
  Admitting them unconditionally would be a D10 bug; the blocked set is 76 and this
  admits 44, because the other 32 have a genuinely *read* role.

### Added — default OFF (opt-in)

- **`RUSTDL_SAT_ENQUEUE_DEDUP`** — records a derived subsumer pair at *enqueue*
  rather than *pop*, giving the worklist an in-queue membership test. On
  `ore_ont_11085` the queue reached 1.07 G entries (8 GB), with ≥414 M of 927 M
  pushes provably duplicates. **OOM-abort at 16.96 GB → completes at 491 MB (35×).**
  Default OFF because it does **not** recover the ontology at a production budget —
  687 s, still DNF at 120 s. It removes the memory wall, not the compute cost.
- **`RUSTDL_LAZY_ABOX_SATURATION`** — elides an EL saturation that is provably dead
  on ABox-free input. Correct, but its **premise was refuted as a performance
  lever**: measured 0.02–0.14 s (0.2–0.3%), RSS flat, because every large ABox-free
  ontology takes the pure-EL fast path and never reaches that call site. The
  "~62% of prep" estimate should not be quoted.

### Behaviour change worth knowing

A bare `InverseObjectProperties` declaration was a common in-tree idiom for forcing
an ontology *out* of the EL fragment in tests. `RUSTDL_FRAGMENT_BARE_DECL` dissolves
that idiom: three canaries used it as a device and now take the fast path. In every
case the **verdict** assertions still passed and only the telemetry assertions
failed, confirming a dispatch change rather than a regression; those canaries now
pin the flag off. New tests should not rely on a bare declaration to leave the
fragment.

### Root causes established

- **`ore_ont_11085`'s ≥21.7 GB is the subsumer worklist**, not the D4 dense
  matrices (re-refuted: both `IdMatrix`es stay at 62 MB) and not Tseitin minting
  (`next_id` never moves). Counterfactual: deleting only its 732
  `SubClassOf(owl:Thing, C)` axioms gives 0.72 s / 166 MB.
- **The hard tail is not the wedge.** `ore_ont_10019` profiles **84.6% main
  tableau** vs 15.3% `hyper::solve`; `ore_ont_1508` is 22,454/22,456 `match_body`
  samples under the *Horn* path. `ore_ont_10019` is a **47-class** ontology using
  0.01 GB that Konclude does in 0.06 s.
- **The "94% unattributed" budget overrun** is `saturate()` and `from_internal()`
  running *before* any deadline check (so `--global-timeout-ms` bounds only the
  search) plus `tier_walk_wall_ms` being a residual subtraction that mis-attributes
  the unbudgeted prep. Not yet fixed.

### Known, not fixed

Two new D10-class correctness bugs (`is_el_concept` admits `Bot` as an ∃-filler
while the lowering drops the axiom; `dkey_components` runs pre-NNF so a post-NNF
`∀p.DKey` is missed — a completeness regression from the 07-20/07-30 DKey gates),
and `classify --json` reporting `"consistent": true` on `family.ofn` where
`rustdl consistent` reports `inconsistent`. See `docs/reviews-2026-08-01/`.

## [0.4.6] — 2026-07-31

Completeness and conversion-scale release. Four ORE ontologies go from
did-not-finish to classifying, and five axiom shapes the EL saturator silently
dropped are now handled. FP=0 verified on the release candidate (soundness net
22/22, closures exact).

### Fixed

- **`⊑ ⊥` completeness — five silently-dropped axiom shapes.** The EL saturator
  admitted these through its fragment gate and then discarded them, so a closure
  could be reported complete while the axiom was ignored: `A ⊓ B ⊑ ⊥` (new
  `ConjunctiveUnsat` rule), `⊤ ⊑ ⊥` (marks every user class unsat at seed time),
  `∃r.A ⊑ ⊥`, and the "poisoned role" family `∃r.⊤ ⊑ ⊥` /
  `ObjectPropertyDomain(r, ⊥)` / `ObjectPropertyRange(r, ⊥)`. Inconsistency is now
  reported from `⊤` being unsatisfiable, **not** from all named classes being
  unsatisfiable — `{A ⊑ ⊥, B ⊑ ⊥}` empties every named class yet has a non-empty
  domain, so the old signal was wrong. Known remaining gap: role-chain-induced
  poison (`SubObjectPropertyOf(Chain(t,u), r)` + `Domain(r) = ⊥`) is still missed.
- **Nominal-forcing range is a `DKey` merge source.** A range filler that forces
  every successor to be the *same* individual collapses them via the o-rule, so two
  distinct data values share one node label. Detected by adversarial review; the
  filler test was replaced by treating any range / `∀` as merge-inducing, because
  `ObjectPropertyRange(p, C)` with `C ⊑ ObjectOneOf(o)` is not syntactically
  detectable. Regression: `tests/dkey_nominal_range_merge.rs`.
- **`realize` no longer hangs on an unbounded internal classify**, and a per-pair
  `NoVerdict` degrades to a sound MISS instead of erroring the whole call.
- **Soundness net fails loudly on missing fixtures.** Absent REQUIRED fixtures used
  to skip while the suite still reported `ok` — of 22 fixture blocks, 9 could skip
  silently. They now fail with the path and the fetch hint.

### Added

- **`RUSTDL_NEG_TO_BOT_GCI`** (default ON, `=0` reverts) — canonicalizes
  `X ⊑ ¬Y` to `X ⊓ Y ⊑ ⊥` pre-NNF, so the EL fast path can take ontologies that
  previously fell to the hybrid path. Logically equivalent, hence FP-safe by
  construction. Measured over ORE: **13 ontologies flip to pure-EL, 5 of which were
  DNF at 60 s**; `ore_ont_9318` 23.93 s hybrid → 0.90 s pure-EL with a
  byte-identical 19,470-row closure.
- **`RUSTDL_DKEY_MERGING_GATE`** (default ON) — skips `DisjointClasses(DKey, DKey)`
  seeding for role components containing no merge-inducing role, where the pairs can
  never be consumed. `ore_ont_9347`: 49,571,087 axioms → 113; classify
  **DNF @703 s / 70.7 GB → 10.72 s / 227 MB**. `ore_ont_11287` also recovered.
- **`RUSTDL_DKEY_COLLAPSE_SPLIT`** (default ON) — distinguishes COLLAPSE merge
  sources (functional / inverse-functional / `≤n`, which force two successors onto
  one node) from BROADCAST sources (a `DKey`-bearing range or `∀`, which put one key
  on every successor), and omits value×value pairs where only broadcast applies.
  **`ore_ont_7607` and `ore_ont_1685`: DNF → complete** (5.4M axioms → ~9k, 7.9 GB →
  0.26 GB); `ore_ont_12182` 46.7 s → 2.4 s with byte-identical answers. Verified
  answer-identical across all **286** affected ontologies.
- **Pseudo-model realize shortcut** (`RUSTDL_PSEUDO_MODEL`, default ON, #57) — prunes
  per-(individual, class) probes against one witness model. Subtractive only, so
  completeness-preserving and FP-safe.
- **Diagnostics.** `RUSTDL_TRACE_RSS` emits per-phase RSS markers (the right tool for
  localising a stall, since the wall-breakdown banner only prints on completion), and
  `RUSTDL_DKEY_SPLIT_STATS` reports how many `DKey` pairs the collapse/broadcast split
  would drop, without changing emission.

### Changed

- **Classify fast paths no longer build a full `PreparedOntology` to read one
  verdict.** Both fast-path sites previously constructed the whole object —
  second EL saturation, `HyperCache`, `ConsistencyCache`, NNF, absorb — solely to
  consult the ABox inconsistency check, then discarded it. They now build only the
  eight fields that check reads. **16.7–35.5% wall** on fast-path ABox ontologies
  (`ore_ont_10073` 9.74 s → 6.28 s), with the hybrid path untouched.

### Notes

- The `Bucket A / Bucket B` characterisation of the did-not-finish tail is
  **falsified** — it was an artefact of which budget each phase honours, not two
  mechanisms. The tail is 12 ontologies and one mechanism. Three candidate causes are
  now eliminated by measurement (axiom volume, deadline enforcement inside the Horn
  fixpoint, and the per-class clause clone at ≤6.3%). See
  `docs/2026-07-30-dnf-tail-is-one-bucket-not-two.md` and
  `docs/handoff-2026-07-31.md`.

## [0.4.5] — 2026-07-26

### Added

- **Explanation surface in Protégé.** rustdl's justifications and proofs are now
  exposed in the Protégé UI:
  - The Explanation ("?") dialog offers **rustdl** (minimal justifications) and
    **rustdl (laconic)** as explanation sources, via the OWL Explanation API.
    Minimal justifications are fail-hard verified against the source ontology
    (anti-fabrication); laconic fragments are sound-by-construction weakenings.
  - The proof view shows rustdl step-level EL proof trees (degrading to a
    single-step justification outside the EL fragment), via the liveontologies
    proof-service extension point. Requires Protégé's proof-explanation plugin
    installed; justifications work without it.
- **`rustdl justify --json`** and **`rustdl prove --json`** — machine-readable
  justifications (with `minimal` / `laconic` / `enumeration_complete` honesty
  flags) and EL proof trees (or a justification fallback), each axiom rendered as
  a self-contained OWL Functional Syntax document. Schemas in
  `docs/json-schema.md`; these are the bridge the plugin consumes.
- **Dropped-axiom surfacing + graceful degradation** (#43): the `classify` /
  `consistent` / `realize` `--json` outputs (and the Python surface) now report
  a `dropped` block of per-kind counts for axioms outside the supported fragment,
  so a sound under-approximation is visible rather than silent.

## [0.4.4] — 2026-07-25

### Added

- **Complex (anonymous) class-expression queries** (#48): satisfiability of an
  arbitrary class expression, subclass-entailment between two class expressions,
  and instance retrieval for a class expression — exposed on the reasoner API,
  Python (`class_expression_satisfiable` / `entailed_subclass` / `instances`),
  and the CLI (`sat-expr` / `subclass-expr` / `instances-expr`, each with
  `--json`). Entailment-backed and sound; the `incomplete` flag marks a sound
  under-approximation. HermiT-oracle-tested.
- **Protégé plugin shows its version in the Reasoner menu** — the reasoner now
  appears as `rustdl <version>` (like ELK/HermiT), via `${project.version}`
  resource-filtering of `plugin.xml`.

### Fixed

- **Wedge clausifier: `DisjointUnion` covering direction** (#40) — the covering
  constraint of `DisjointUnion(C, D₁ … Dₙ)` is now clausified in both directions,
  closing a wedge-classify completeness gap.

## [0.4.3] — 2026-07-25

### Added

- **Protégé plugin now answers the inferred query surface** exposed by the
  reasoner in 0.4.2's groundwork (#44–#47): object/data **property hierarchy**,
  **disjoint** classes & properties, **same/different individuals**, and
  **object/data property values** — previously the plugin returned empty node
  sets for these. Wired to the new `disjoint` / `property-hierarchy` /
  `individuals` / `property-values` `--json` subcommands; the plugin advertises
  all nine OWLAPI `InferenceType`s and surfaces each query's `incomplete` flag as
  a logged sound-under-approximation warning. Only complex-class-expression
  queries remain unbacked.

### Fixed

- **Inferred-query completeness honesty (`--json` `incomplete`).** `disjoint` /
  `individuals` no longer report `incomplete:false` when a per-pair probe hits
  the node-cap on the unbounded path; `inferred_object_property_values` now gates
  `incomplete` on the ABox saturator's actual edge-complete fragment (a sound
  over-approximation) instead of a mismatched proxy — so `incomplete:false` is a
  genuine "no entailed edge missed" guarantee. Plus doc/test hardening across the
  new query surface.
- **Protégé plugin: inconsistent ontologies** now surface as
  `InconsistentOntologyException` (Protégé's standard inconsistency state) rather
  than a generic reasoner error, for the new query families too.

## [0.4.2] — 2026-07-24

### Added

- **Protégé plugin auto-update.** The plugin bundle now advertises an
  `Update-Url`, and the repo hosts an `update.properties` descriptor that the
  release workflow keeps current on every tag — so an installed rustdl plugin
  offers new versions through Protégé's **Check for updates**. (Registration in
  Protégé's in-app "Check for plugins" catalog is a separate one-time step with
  the Protégé maintainers.)

_Plugin packaging only; the Rust reasoner, wheels, and CLI binaries are
identical to 0.4.1._

## [0.4.1] — 2026-07-24

### Fixed

- **Protégé plugin now appears in the reasoner menu.** The v0.4.0 plugin jar's
  `plugin.xml` used a `<reasonerFactory name=.. factoryClass=../>` element, but
  Protégé's `org.protege.editor.owl.inference_reasonerfactory` extension point
  reads `<name value=../>` and `<class value=../>` **child elements** (as ELK and
  HermiT do). With the wrong schema Protégé loaded a null class name, threw an
  NPE, and dropped rustdl from the reasoner list. Verified in Protégé 5.6.9.
- gson is now embedded as a nested jar (`inline=false`, matching the ELK/km
  packaging) rather than unpacked, so no stray `module-info.class` lands loose
  in the OSGi bundle.

_No Rust/reasoner changes; this release only corrects the Protégé plugin
packaging (the wheels and CLI binaries are identical to 0.4.0)._

## [0.4.0] — 2026-07-24

### Added

- **Machine-readable `--json` output** on `classify`, `consistent`, and
  `realize` (a versioned `schema_version: 1` contract, golden-tested) — a stable
  bridge for tooling that needs to parse rustdl's results rather than scrape the
  human tab/`#`-comment output. See `docs/json-schema.md`.
- **Standalone cross-platform CLI binaries**, built in CI on every release and
  attached to the GitHub Release with `SHA256SUMS`: `x86_64`/`aarch64` Linux
  (fully static, musl), Apple-Silicon macOS, and Windows x86_64 (static CRT).
  See `docs/cli-binaries.md`.
- **Protégé reasoner plugin** (`protege/`): rustdl as a first-class Protégé
  reasoner — consistency, class hierarchy, unsatisfiable classes, and class
  assertions (types/instances) — with the platform binary bundled in the plugin
  jar, so there is no separate binary install or PATH setup. It is an OWLAPI
  `OWLReasoner` (BUFFERING) whose flag-driven `precomputeInferences` maps
  `CLASS_HIERARCHY`→`classify` and `CLASS_ASSERTIONS`→`realize` over the `--json`
  bridge, with a per-pair classify budget (`rustdl.pair.timeout.ms`) so hard
  ontologies degrade to a sound incomplete classification rather than hang. See
  `docs/protege-plugin.md`.

### Fixed

- Test and documentation hardening for the #38 completion-graph merge fix and
  the #39 nominal-cardinality realize typing.

## [0.3.41] — 2026-07-24

### Fixed

- **Completion-graph merge could corrupt the edge set (`remove_edge_recorded`).**
  `TableauContext::merge_into_with_deps`, when re-anchoring a merged node's
  incoming edges, located the forward edge on the union-find representative
  `y_eff = resolve(y)` but searched the mirror in-edge for the *unresolved*
  snapshot node `(role, y)`. When `y` had since merged into `y_eff`,
  `source.in_edges` can hold both a stale orphaned `(role, y)` and the live
  `(role, y_eff)`, so the wrong mirror was removed — a `debug_assert_eq!` panic
  in debug builds, and in release a silent wrong-edge removal (edge-set
  corruption). Now searches the mirror for `(role, y_eff)`, consistent with the
  forward-edge lookup and the `add_edge` forward/mirror pairing invariant.
  Surfaced by the issue #35 v4 reproducer; fixes #38. (The symmetric outgoing
  re-anchor was reviewed and is unaffected — it disambiguates by the per-entry
  stored endpoint.)

## [0.3.40] — 2026-07-23

### Fixed

- **`realize` / `materialize_inferred_class_assertions` no longer hangs on the
  issue #35 v4 nominal + number-restriction pattern** (`ObjectMinCardinality` +
  `ObjectOneOf` covering + `ObjectPropertyDomain`). At default settings realize
  on the 3-axiom reproducer now completes in ~0.75 s (previously non-terminating
  / >300 s). The fix is a deterministic **safety net**, not a completeness fix —
  realize returns a sound under-approximation (a MISS, never a false type) on
  inputs it cannot bound:
  - **Default per-pair realize bound restored.** `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`
    now defaults to **750 ms** when unset (was: unbounded since 0.3.18); `=0`
    opts back into unbounded. Bounds each per-individual instance probe → realize
    terminates fast with a sound MISS. Affects only `realize`/`instances_of`/
    `is_instance_of` — not `classify` or `is_consistent`.
  - **Deterministic node cap.** `RUSTDL_MAX_NODES` (default 50000, `0` disables)
    caps the deadline-free tableau search; a trip yields a distinct `NodeCap`
    verdict that maps to `Ok(None)` (sound MISS / consistent under-approximation),
    with a **hard early-return** so it stops promptly. Never `Err`, never a panic,
    never a hang.

### Deferred / known-limitation

- The intended **complete** fix for issue #35 v4 — "nominals-first scheduling"
  (`RUSTDL_NOMINAL_FIRST`, **default OFF / opt-in**) — was implemented but
  **proven not to bound the reproducer**: `ObjectPropertyDomain(r,A)` absorbs to
  an untriggered residual disjunction that the concept-rule-keyed guard never
  intercepts, and the covering-disjunction + cardinality merge regenerates
  without bound. The scheduling machinery is left in place, dormant behind the
  opt-in flag, as the foundation for a proper redesign (sound nominal-aware
  blocking or the NN-rule). A HermiT-matching realization on this pattern remains
  a known limitation. See
  `docs/superpowers/specs/2026-07-23-nominal-cardinality-realize-termination-design.md`
  (§ Outcome) and the plan
  `docs/superpowers/plans/2026-07-23-nominal-cardinality-realize-termination-plan.md`.

## [0.3.39] — 2026-07-23

### Performance

- **Classify subsumption oracle: amortize the per-pair `ClauseIndexes` rebuild
  (wedge-heavy converging classify ~11–13% faster).** `HyperCache::decide_with_stats`
  cloned the full clause vector and rebuilt the entire `ClauseIndexes` on every
  decided pair — measured 13,772 rebuilds × ~34.6k clauses on `ore_ont_1508`, and
  11–15% of self-time on converging wedge-heavy classify. It now reuses the
  shared base `Arc<ClauseIndexes>` (built once in `HyperCache::build`) and applies
  only an O(#appended-clauses) per-pair delta: a `ClauseIndexSink` trait routes
  the base build and the per-pair delta through one shared `index_one_clause`
  (so `x_trigger`, `match_plans`, nonhorn/empty-body, and disjoint-pairs entries
  can never diverge), the engine branch-routes `clause(ci)`/`match_plan(ci)`
  between the shared base slice and a small per-pair extras slice, disjointness
  is read via a base+per-pair overlay (no HashSet clone), and the pair-invariant
  value-disjoint clauses are folded into the base once. **Verdict-preserving by
  construction:** classify closures byte-identical with the optimization on vs
  off (`RUSTDL_CLASSIFY_AMORTIZE_IDX=0`) and vs the pre-change baseline across
  ro/sio/sulo/pizza/galen + `ore_ont_1508`/`12698`; full suite green; a delta-vs-
  full-`build_clause_indexes` equivalence unit test guards the per-clause routine.
  `RUSTDL_CLASSIFY_AMORTIZE_IDX=0` restores the old clone+rebuild path. (Also
  fixes a latent OOB: the pre-existing prebuilt-index path pre-applied the
  Q-clause's `x_trigger` entry but not its `match_plans` entry.) Plan + advisor
  review: `docs/superpowers/plans/2026-07-23-classify-clauseindex-amortization-plan.md`.

## [0.3.38] — 2026-07-23

### Performance

- **Wedge `HyperEngine::is_blocked`: drop the per-call candidate-bucket clone.**
  The wedge's double-blocking check (the hottest self-time leaf in a wedge
  search, exercised by every classify pair and consistency query) cloned the
  parent-role candidate bucket out of `block_index` on every call, just to
  release the borrow before mutating `stats`. It now iterates the bucket in
  place (the immutable `block_index` borrow coexists with the `nodes` borrows;
  `block_compares`/`blocks_fired` accumulate in loop-locals written after the
  loop), removing a per-call heap allocation on the hot path. Behaviour-identical
  — same candidates, order, subset-pair block decision, and stats; full
  tableau+reasoner suite green, verdicts unchanged. (Profiling note: the residual
  ORE consistency cost, e.g. `ore_ont_9899` ~21 s, is a *convergence* wall — both
  the wedge and the tableau fall-through run their full deadline and return the
  correct-but-timeout-derived `consistent`, Konclude-confirmed — not a hot loop
  this addresses; see `docs/superpowers/plans/2026-07-23-wedge-isblocked-labelsig-prefilter-plan.md` §0/§8.)

## [0.3.37] — 2026-07-23

### Performance

- **ABox-saturation disjoint-clash checks indexed (ORE ABox consistency: e.g.
  `ore_ont_9899` pre-check ~27.5 s → ~0.5 s).** After the 0.3.36 chain index,
  `saturate_abox_consistency`'s Rule 8 (disjoint clash) was still
  `O(|disjoint_pairs| × |individuals|)` re-scanned every fixpoint iteration, and
  Rule 7b (functional existential-marker clash) did the same via a linear
  `disjoint_pairs` scan inside a fillers² loop — the dominant cost on ORE ABox
  ontologies that declare disjoint classes. Now a `disjoint_of` symmetric class
  adjacency + a normalized membership set are built once before the fixpoint;
  Rule 8 is type-driven (for each individual, for each of its types, check a
  told-disjoint partner — `O(Σ types × partners)`, guarded so disjoint-free
  ABoxes stay zero-cost) and Rule 7b uses O(1) membership. Verdict-preserving by
  construction (Rules 7b/8 write only the `clash` bool — no types/edges, no
  downstream consumer): 79/79 ORE ABox ontologies verdict-identical
  indexed-vs-brute (incl. all 10 inconsistent), corpus consistency unchanged.
  `RUSTDL_ABOX_DISJOINT_BRUTE=1` restores the pre-fix scans for A/B. Broadly
  applicable (any ABox ontology with disjoint classes), unlike the family-scoped
  0.3.36 chain index. The residual ORE consistency cost is now the hybrid
  tableau, not the pre-check. Plan + advisor review:
  `docs/superpowers/plans/2026-07-23-abox-saturation-disjoint-index-plan.md`.

## [0.3.36] — 2026-07-23

### Fixed

- **`realize` / `materialize_inferred_class_assertions` no longer hang on an
  inconsistent ontology.** Off the saturation-eligible fragment, realize ran a
  `{a} ⊓ ¬C` tableau probe per (individual, class); on an inconsistent KB every
  such membership holds vacuously, so this was both wrong to report as a
  meaningful realization and — on a *deep* inconsistency the ABox-saturation
  pre-check catches but classify's pattern checks do not (e.g. `family.ofn`) — a
  multi-minute-to-hours stall over an ABox that never cheaply clashes. Pre-fix it
  could even return a degenerate `Ok` (an individual typed into mutually-disjoint
  classes). `realize_internal` now returns `Err(Inconsistent)` when
  `saturate_abox_consistency` reports a clash, matching the sibling
  `materialize_{object,data}_property_assertions`. Sound under-approximation
  (clash ⇒ genuinely inconsistent), so consistent ontologies are unaffected.

### Performance

- **ABox-saturation role-chain closure: index the inner leg (family
  `is_consistent`/`realize` ~20 s → ~1.3 s, ~15×).** `saturate_abox_consistency`'s
  Rule-4 role-chain phase found "the r-edges leaving node `b`" with an O(E)
  linear rescan of the edge snapshot, nested under the outer edge loop, per chain
  rule, every fixpoint iteration — on `family.ofn` (508 individuals, ~267 k-edge
  transitive closure) that was ~21 s of the ~21.6 s total. It now looks the inner
  leg up in `(role, src)`/`(role, dst)` indexes (O(fan-out)), byte-identical to
  the old scan by construction (same snapshot, same candidate order, same
  derivation schedule). Verdict- and closure-preserving: 79/79 ABox-bearing ORE
  ontologies verdict-identical indexed-vs-brute, closure edge-set byte-identical
  on a transitivity+inverse-in-chain+symmetric fixture. `RUSTDL_ABOX_CHAIN_BRUTE=1`
  restores the pre-fix scan for A/B. The win is scoped to chain-closure-dominated
  inputs (family and its class); broad ORE consistency cost lives in the tableau,
  not this phase (separate follow-up). Plan +
  advisor review: `docs/superpowers/plans/2026-07-23-abox-saturation-chain-index-plan.md`.

## [0.3.35] — 2026-07-23

### Fixed

- **Realize / consistency / satisfiability hang on defined-class ontologies with
  a nominal-anchored `∃`-cycle ([#35], `hang_v3` core).** A `{a} ⊓ ¬C` instance
  probe over `Person ⊑ ∃hasMother.Woman` + `Woman ⊑ Person` (from `Woman ≡ …`) +
  the covering `Person ≡ Man ⊔ Woman` + a property domain, with an `ABox` edge
  `isMotherOf(a,b)`, builds an infinite maternal `∃`-cycle **anchored at a
  nominal root**. Ancestor-scoped pair-blocking cannot block that chain — the
  pairwise parent-subset condition never holds near the nominal anchor — so the
  completion graph grows near-unbounded and each probe is pathologically slow
  (~70 s for `realize` on the 6-axiom core; `realize` /
  `materialize_inferred_class_assertions` run one probe per (individual, class),
  aggregating that into a multi-minute-to-hours stall on the source KG). The
  0.3.34 deep-cap fix only let each probe eventually finish, slowly; this is the
  underlying blocking condition behind the successive #35 cores. Fixed by
  enabling **anywhere-blocking** (Motik/Shearer/Horrocks) on the deadline-free
  query paths (`is_consistent` / `is_class_satisfiable` / un-timed
  `realize` / `instance`), which blocks the chain against any earlier
  non-nominal node and bounds the graph. `hang_v3` `realize`: ~70 s → 0.04 s,
  verdicts matching HermiT (`a`, `b` are just `owl:Thing`; consistent).
  Deadline-bounded paths (classification pairs, timed realize probes) keep
  ancestor-blocking — a 152-ontology ORE + curated-corpus bake-off confirmed
  anywhere-blocking is verdict-identical there (152/152 + corpus byte-identical,
  0 panics, no reproducible wall regression), so the classify hot loop is left
  untouched. Env override: `RUSTDL_ANYWHERE_BLOCKING=1` forces it on everywhere
  (incl. classify), `=0` forces the pre-fix ancestor-only behaviour.

[#35]: https://github.com/MaastrichtU-IDS/rustdl/issues/35

## [0.3.34] — 2026-07-22

### Fixed

- **Realization / consistency / satisfiability hang on disjunction-dense
  ontologies with defined classes ([#35]).** `is_consistent`,
  `is_class_satisfiable`, and un-timed `realize` (the query paths with no
  deadline) could hang indefinitely (>300 s) on a small ontology whose
  completion graph is bounded by pair-blocking (~200–330 nodes) but whose
  `EquivalentClasses` reverse-directions plus a class-union absorb into several
  open `⊔`s per node. A clash-free model there needs hundreds of sequential
  `⊔`/`choose` decisions — more than the old `MAX_SEARCH_DEPTH = 256` recursion
  cap. A depth cutoff returns `DepthLimit`, which carries no clash dependencies,
  so dependency-directed back-jumping could not prune and the driver enumerated
  the exponential `⊔`-space without terminating. Termination on these paths now
  rests on pair-blocking (a finite graph ⇒ a finite decision count): the search
  runs with a deep cap on a dedicated large-stack thread, so blocking does the
  bounding and the recursion stays stack-safe. Deadline-bounded paths
  (classification pairs, timed realize probes) are unchanged — they check the
  deadline at every recursive entry, cannot hang, and a cap hit is a sound MISS —
  so the classify hot loop and its benchmark walls are untouched. This is the
  tableau counterpart to the 0.3.31 realize saturation fast-path: that one keeps
  realize off the tableau on the EL/Horn fragment; this one fixes the tableau
  itself for the off-fragment case.

[#35]: https://github.com/MaastrichtU-IDS/rustdl/issues/35

## [0.3.33] — 2026-07-22

### Fixed

- **`--global-timeout-ms` now actually bounds the reasoning wall** (it didn't on
  large out-of-EL ontologies in 0.3.32). Root cause (profiler-identified): `decide`
  cloned the entire `ConceptPool` (~200k concepts) plus set up the tableau context
  *before* checking the deadline, so under a global budget the tens of thousands of
  post-deadline probes each paid a full pool clone even though the search would
  instant-timeout. Now `decide` fast-exits when the deadline is already spent,
  before the clone. Also bounded the post-deadline `timed_out_pair_ids`
  materialization (was O(n²): ore_ont_3215 built a 3.3-billion-tuple vector) — the
  sweep/tier-walk record one marker per class and break; the entailment-matrix BFS
  uses a generation-stamped visited buffer. **ore_ont_3215 (54,973 classes) at
  `--global-timeout-ms 30000`: 317 s / 26 GB → 42 s / 3 GB**; several other
  disjunctive giants recover from timeout. **Verdict-preserving: 1630/1630 ORE
  ontologies byte-identical before-vs-after on default (no-deadline) runs** (the
  fast-exit only fires when the deadline is already expired). See
  `docs/2026-07-22-global-timeout-fastbail.md`.

### Note

- The 0.3.32 description of `--global-timeout-ms` as bounding "total time" was
  overstated and is corrected: it bounds the *reasoning/probing* wall, not the
  fixed saturation + preprocessing overhead (which is not deadline-gated).

## [0.3.32] — 2026-07-22

### Added

- **`classify --global-timeout-ms N`** (CLI). A total wall-clock budget for the
  whole classification (`0` = unbounded, the default), complementing the existing
  `--pair-timeout-ms`. Each probe is cut at the smaller of the per-pair budget and
  the time left on the global deadline; pairs still undecided at the deadline
  default to "not subsumed" — a sound under-approximation (FP=0, real subsumptions
  may be missed). Wires the reasoner's existing `classify_with_budget` entry point
  to the CLI; the `INCOMPLETE` warning now names whichever bound was hit.

### Changed

- **Python `classify` / `classify_bytes`: timeout kwarg renamed
  `global_deadline_ms` → `global_timeout_ms`** for parity with the CLI flag and
  with `per_pair_timeout_ms`. `global_deadline_ms` is kept as an accepted
  **deprecated alias** (emits `DeprecationWarning`), so existing code keeps working
  — no breaking change.

## [0.3.31] — 2026-07-21

### Fixed

- **Realize saturation fast path — ends the issue #35 realization hang.**
  `realize` / `is_instance_of` / `instances_of` (and the Python
  `materialize_inferred_class_assertions`) ran the full SROIQ tableau
  (`{a} ⊓ ¬C` probe) for every (individual, class) pair. On an EL/Horn ontology
  with a defined class (`≡` + `∃`) + property domain + a property assertion, the
  two non-absorbable GCIs from the `≡` definitions let every node speculatively
  pick the defined class → generate a `∃` successor → recurse; the ⊔-search
  burned 100k+ branches over a blocked ~134-node graph and never terminated
  (> 300 s hang), while `classify` on the same file was instant (saturation fast
  path). realize had no such gate. New `owl_dl_saturation::saturate_for_realize`
  materializes each named individual as a nominal class `N_a` and seeds
  `N_a ⊑ C` (ClassAssertion), `N_a ⊑ ∃r.N_b` (ground edge ⇒ domain +
  existential-LHS firing) and `N_b ⊑ Rng` (ground range); entailed types are
  `subsumers_of(N_a) ∩ named classes`. `realize_saturation_eligible` gates the
  three individual queries onto this path (TBox in the saturator-complete
  fragment **and** every ABox axiom a shape the seeding captures — atomic/⊓
  `ClassAssertion`, non-inverse `ObjectPropertyAssertion`; `SameIndividual` /
  inverse fall back). **Complete == the tableau on the fragment** (incl. the
  conjunctive-LHS `x:D1, x:D2, D1 ⊓ D2 ⊑ E ⊨ x:E` case), **sound by
  construction**, terminating (no tableau). Off-fragment keeps the identical
  tableau path plus an opt-in per-pair deadline `RUSTDL_REALIZE_PAIR_TIMEOUT_MS`
  (default unset ⇒ no bound; restores the caller-side bound removed in 0.3.18).
  `RUSTDL_REALIZE_SATURATION=0` reverts. FP=0 preserved; `classify` untouched.
  See `docs/2026-07-21-realize-saturation-fast-path.md`.

## [0.3.30] — 2026-07-21

### Changed

- **Sparse `Classification.entailed` matrix** — closes the giant-ontology memory
  + hierarchy-print wall (the D4 residual). The class-subsumption result was a
  dense `Vec<FixedBitSet>` n×n matrix allocated up front (n²/8 bytes regardless of
  content): on `ore_ont_868` (981,151 classes) that is 112 GB, and the O(n²)
  hierarchy print (`equivalent_classes`/`direct_subsumers` scanning `0..n` per
  class) did not finish in 20 minutes. New adaptive `EntailmentMatrix`:
  `Dense(Vec<FixedBitSet>)` for ≤ 60k classes (every curated fixture — byte-
  identical to the old path) / `Sparse(Vec<Vec<u32>>)` above (ascending-sorted
  subsumer rows, unsatisfiable rows elided). A single `entails(i,j)` choke-point
  reintroduces `⊥ ⊑ *` for unsatisfiable subjects; the accessors iterate the
  sparse row O(k) instead of scanning `0..n`. **`ore_ont_868` classify:
  TIMEOUT (> 20 min) / 116 GB peak → 69 s / 3.3 GB, full 981,153-line hierarchy.**
  Verdict-preserving: dense-vs-sparse byte-identical on galen/sio; corpus
  FP=0/MISSED=0 unchanged; galen wall unchanged (stays on the dense path). See
  `docs/2026-07-21-sparse-classification-results.md`.

## [0.3.23] — 2026-07-18

### Added

- **`render_manchester(path) -> list[str]`** (Python binding). Renders every
  logical axiom of the ontology at `path` as a Manchester syntax string,
  reusing the same `AsManchester` renderer `justify`/`justify_all`/`repair`
  already use — declarations, imports, and ontology-level annotations are
  filtered out as non-logical noise. Lets downstream consumers (e.g. a
  reasoner service that only has whelk/rdflib axioms) render an ontology to
  Manchester without going through a query/justification call.

## [0.3.21] — 2026-07-02

### Added

- **Opt-in defined-sup VERIFY sweep** (`RUSTDL_CLASSIFY_DEFINED_SWEEP`, **default
  OFF**). For a class `D` defined via a non-EL body (`¬`/`⊔`/`∀`), the wedge's
  label countermodel is an unreliable counterexample, so the label heuristic can
  prune a true `cand ⊑ D`. When enabled, the defined-sup sweep bypasses the label
  prune for defined sups and verifies each candidate with the full tableau. Sound
  (FP=0 by construction — only tableau-confirmed edges). Closes complement/
  disjunction-defined subsumptions the closure-guided walk can't see
  (ORE `ore_ont_15167` 42→34 MISSED). Default OFF: corpus-invisible and ~2× wall.
  See `docs/ore-sweep-2026-07-01.md`.

## [0.3.20] — 2026-07-01

### Added

- **`entails(ObjectPropertyAssertion)` / `justify property` now confirm RBox-derived
  edges** ([#28]). The oracle unions the RBox-complete `materialize` edge set
  (transitivity / symmetry / inverse / `SameIndividual` / `ObjectHasValue`) with the
  existing NegOPA inconsistency probe — sound by composition (the materialize set was
  validated FP-free vs HermiT in #26), strictly more complete.
- **`materialize_data_property_assertions` now folds `SameIndividual`** (`a≡b`,
  `dp(a,v)` ⟹ `dp(b,v)`), guarded by a new HermiT/ROBOT data-property-assertion
  oracle (`materialize_data_matches_hermit_oracle`).

### Fixed

- **EL saturator: `ObjectHasSelf` self-loop now propagates super-role range.**
  `X ⊑ ∃R.Self`, `R ⊑* S`, `range(S)=C` ⟹ `X ⊑ C` (the rule previously read only the
  direct `range(R)`). Sound — the self-loop successor coincides with `x`, so the range
  obligation lands on `x` itself. Closes an ORE-2015 completeness gap (`ore_ont_4827`
  MISSED 79→0); FP=0 / MISSED=0 corpus-wide.

## [0.3.19] — 2026-06-29

### Fixed

- **`materialize_inferred_property_assertions` now materializes symmetric,
  `SameIndividual`, and `ObjectHasValue` entailments** ([#26] audit follow-up to
  the v0.3.18 transitive-closure fix). The ABox edge-saturator backing the
  materializer was a consistency-pre-check clash-finder that under-computed these
  ground entailments while the docstring over-claimed them:
  - **Symmetric** (`SymmetricObjectProperty(R)`, `a knows b` ⟹ `b knows a`) —
    was claimed but never implemented, same as transitivity had been.
  - **`SameIndividual`** (`a≡a'` ⟹ edges/types fold across the class).
  - **`ObjectHasValue`** (`a : ∃R.{b}`, asserted or via `C ⊑ ∃R.{b}` + `a:C`,
    ⟹ ground edge `R(a,b)`).

  All sound (corpus closure-diff byte-identical, FP=0/MISSED=0) and they also
  close matching gaps in the ABox consistency pre-check. Adds the materialize
  regression coverage the issue noted was missing.

## [0.3.18] — 2026-06-29

### Fixed

- **`materialize_inferred_property_assertions` now includes the transitive (and
  chained) closure of object-property assertions** ([#26]). For
  `TransitiveObjectProperty(R)` it previously returned only one-step edges
  (`a→b`, `b→c`) and omitted the composed `a→c`. Root cause: the ABox
  edge-saturation backing the materializer handled sub-property / inverse /
  symmetric / declared role-chains but had no transitivity rule. Transitivity is
  now registered as the self-chain `R ∘ R ⊑ R` and closed in the same fixpoint,
  so it composes with the hierarchy/inverse/chain rewrites. Sound (every edge is
  entailed; corpus closure-diff byte-identical, FP=0/MISSED=0) — also closes a
  completeness gap in the ABox consistency pre-check.

[#26]: https://github.com/MaastrichtU-IDS/rustdl/issues/26
[#28]: https://github.com/MaastrichtU-IDS/rustdl/issues/28

## [0.3.17] — 2026-06-28

### Changed

- **`classify` is now bounded by default — it can't hang on wine-class
  ontologies.** The Python default ran each pair at 1000 ms with no global
  bound, so total time grew with the pair count and could hang on combinatorial
  nominal+cardinality+disjunction inputs. New defaults:
  - **`per_pair_timeout_ms` 1000 → 100.** Measured completeness floor: at 100 ms
    the full Konclude-oracle corpus is FP=0/MISSED=0 byte-identical (real corpus
    28 s → 12.8 s, ~2.2×). 25 ms was rejected — it flakily drops 4–8 real
    subsumptions on the standard pizza fixture.
  - **new `global_deadline_ms` = 60000** — bounds the *total* wall (the backstop
    the per-pair cap can't provide). Each probe is cut at
    `min(per_pair, remaining global)`.

  Set either bound to `0` to disable it; both `0` = unbounded/complete. Sound at
  every setting — cut pairs default to "not subsumed" (FP=0); the
  `IncompleteClassificationWarning` and `Classification.complete` /
  `.timed_out_pairs` report any incompleteness.

### Added

- `owl_dl_reasoner::classify_with_budget(ontology, per_pair, global)` — public
  combined per-pair + global-deadline classify entry point.
- `owl-dl-bench corpus --pair-timeout-ms <N>` — per-pair cap for the corpus
  harness (it previously ran unbounded and hung on wine-class inputs);
  `bench-corpus/` fixtures added.

## [0.3.16] — 2026-06-27

### Internal

- **Saturation-only closure-diff mode** (`ORE_ONE_SAT_ONLY=1`) in the
  `konclude_closure_diff` test harness: computes rustdl's closure from the
  saturation-only path (a global fixpoint, no per-class wedge) and diffs it
  against the Konclude oracle. Diagnostic for whether the sound-but-under-
  approximate saturator is already complete on ontologies whose per-class wedge
  classify is too slow to finish. Test-only and env-gated; no engine change.

## [0.3.15] — 2026-06-27

### Performance

- **Restrict the MRV disjunction scan to anchored clauses.**
  `find_open_disjunction` (the wedge's most-constrained-variable ⊔-scan) used to
  examine every `(node × non-Horn clause)` pair per call — up to ~35k pairs/call
  on large ORE ontologies. A disjunctive clause can only be an *open* ⊔ at a node
  when its X-class atoms are in that node's label, so the scan now iterates a
  precomputed ascending `(clause, first-X-class anchor)` list and skips an
  anchored clause via an O(1) `has(anchor)` check (the residual role-only/empty
  bodies are always scanned). Soundness is termination-only here — MRV's choice
  is verdict-invariant and no open ⊔ is missed; ascending order keeps the
  tie-break identical (closures byte-identical, FP=0/MISSED=0 corpus-wide).
  **sio −12%, ore-15672 −10%, wine@1ms −18%, ore-10908 −5%**; flat on EL.

## [0.3.14] — 2026-06-27

### Performance

- **Precompute per-clause match plan (matcher hot loop).** `match_body` — the
  wedge's #1 hotspot by profiling — used to re-partition the clause body
  (role/class/X-class atoms) and re-run the variable-tree `eval_order` on every
  `(clause, node)` call, even though both depend only on the immutable clause
  body. Each clause's `(role_atoms, other_classes, X-classes, eval_order)` (or
  its "unsupported" verdict) is now computed once at index-build and stored in
  the Arc-shared `ClauseIndexes`. Sound by construction (memoizes immutable
  clause-derived data — matches and verdicts byte-identical). **ore-10908
  −8…−11%** (the matcher-heaviest classification), sio −2%; flat on EL and
  tier-walk-bound workloads. The companion to the v0.3.12 `SmallVec`/membership
  matcher wins (which cut allocation; this cuts the recompute).

## [0.3.13] — 2026-06-27

All changes below are **sound** — FP=0/MISSED=0 byte-identical against the
Konclude∩HermiT oracle across the full corpus (wine, galen, notgalen, sio,
ore-10908, ore-15672, pizza, alehif, ro, sulo, bibtex).

### Performance

- **Coupled-saturation precompletion seed (`RUSTDL_SAT_SEED`, default-ON).** The
  classify path now seeds the per-class wedge search with the saturator's named
  subsumers (SP2) and derived existential facts (SP3) — Konclude-style coupled
  saturation. Collapses wine's hard nominal/disjunctive model builds:
  **wine classify 49s → 3.2s (~15×)**, sound. Pairs with MRV ⊔-ordering and the
  adaptive label-cache deadline.
- **Value-derived type-disjointness + tautology-skip (default-ON).** Types forced
  to distinct nominal values on a functional role are treated as disjoint, and
  `a ⊔ ¬a` complement disjunctions are skipped — together they make wine's
  descriptor value-partition fragment tractable (the 8 previously-hardest classes
  now resolve in milliseconds).
- **Label-cache deadline floor 1000ms → 50ms.** The per-class label-build budget
  is `n × per_pair` (the refute-the-row break-even); the old 1s floor sat above
  that and over-invested at tight per-pair caps. Lowering it gives **wine
  −39% at `--pair-timeout-ms 1`** (1.54s → 0.94s). Inactive at the default cap.

### Completeness

Two sound completeness levers (default-ON; pure gains — close real subsumptions,
never introduce false ones):

- **Nominal-filler typing (`RUSTDL_NOMINAL_TYPING`).** `ClassAssertion(C, a)` now
  types the nominal filler so `∃R.{a} ⊑ ∃R.C` is derived (object value-membership,
  the analog of the data D6 lever). DMOP MISSED 31→0.
- **ObjectOneOf common-subsumer (`RUSTDL_ONEOF_SUBSUMER`).** For an enumerated
  class `X ≡ ObjectOneOf(a₁…aₙ)`, `X ⊑ C` is seeded when every member `aᵢ` is
  typed `C` (LHS ⊔-elimination). ORE `ore_ont_5107` MISSED 6→0.

## [0.3.12] — 2026-06-22

### Performance

Three FP-safe constant-factor wins in the hypertableau **wedge** matcher hot loop
(found by profiling; each sound and complete-preserving — closures **byte-identical
corpus-wide**, verified across the whole arc):

- **Matcher allocation reduction (`SmallVec`).** The per-call / per-recursion scratch
  in the wedge's clause matcher (`hyper.rs`) — `match_body` / `enumerate_matches`
  buffers (`role_atoms`, `other_classes`, `targets`), the `Binding` type itself (kills
  the per-match `clone`), and `eval_order`'s scratch — now stays inline instead of
  heap-allocating. Allocator self-time on the wedge hot path dropped from ~35% to ~1%.
- **Linear-scan label membership.** `HyperNode::has` was a binary search over a sorted
  label slice; profiling showed nodes carry only ~5 labels over a universe of hundreds
  to thousands, so the binary search was mostly branch-misprediction. Replaced with a
  branch-predictable linear scan + early-exit (labels stay sorted, same result).

Cumulative effect (vs the pre-arc baseline): **~10–19% faster on out-of-EL SROIQ
classification** (ore-10908 −18.6%, sio −13.9%, ore-15516 −13.2%) and **~2× on the
matcher-bound `family` inconsistency case** (125s → 63s, verified). Flat on EL
ontologies (they route to the saturator, untouched). A `FixedBitSet` label
representation was scoped and rejected by a profiling study (a dense per-node bitset
would bloat the wedge's frequent node-clones 2–65× on sparse-wide nodes — net-negative;
see `docs/wedge-label-bitset-p0-results.md`).

## [0.3.11] — 2026-06-22

### Added

- **Manchester syntax (`.omn`) input.** rustdl now *reads* OWL Manchester syntax,
  not just writes it — `classify`/`debug`/`diagnose`/`justify`/`repair`/`report`
  accept `.omn` files (CLI auto-detects by content sniff + extension; Python
  auto-detects by extension, or `classify_bytes(data, format="omn")`). Front-end
  only — no engine change, FP=0 structurally untouched. rustdl already rendered
  explanations in Manchester; input completes the symmetry. The reader is the
  conformance-tested `horned_owl::io::omn::reader` from the pinned fork rev (no
  dependency on the upstream PR merging).
- **Python QA tutorial** (`docs/python-ontology-qa.md`) — an end-to-end "diagnose
  and fix a broken ontology" walkthrough (classify → `debug()` → justify/repair →
  fix → read inferred facts), fully Manchester-faced and CI-guarded against rot.
  Linked from the main and PyPI READMEs.

[0.3.12]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.3.12
[0.3.11]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.3.11

## [0.3.10] — 2026-06-21

> Note: the changelog was not maintained for 0.3.2–0.3.9; this entry covers the
> user-facing additions landing in 0.3.10. See `CLAUDE.md` and
> `docs/superpowers/specs/` for the full engineering record of intermediate work.

### Added

- **Explanation & debugging suite** — rustdl is now an ontology-*debugging* tool, a
  niche the fast reasoners (Konclude has no built-in justification/explanation) don't
  serve. All sound by construction; read-only (FP=0 untouched).
  - `rustdl justify --laconic` — weakens each justification axiom to its responsible
    *fragment* (Horridge-style laconic justifications, sound structural weakening).
  - `rustdl diagnose` — partitions unsatisfiable classes into **root** causes vs
    **derived** collateral, and justifies the roots ("where to start fixing");
    detects global inconsistency too.
  - `rustdl repair` — minimal axiom-removal sets to break an unwanted entailment
    (Reiter diagnoses = minimal hitting sets over all justifications), each **verified**.
  - `rustdl report` — a self-contained HTML debugging report (summary + diagnose
    roots/derived + per-root justification + repairs), no external resources.
- **Inference materialization** (Python + reasoner API):
  - `materialize_inferred_property_assertions` — inferred **object** property
    assertions over named individuals (hierarchy / inverse / symmetric / role chains /
    transitivity); also CLI `rustdl realize --properties`.
  - `materialize_inferred_data_property_assertions` — inferred **data** property
    assertions (5-tuple incl. datatype + language tag).
  - `materialize_inferred_subobjectproperty_axioms` /
    `materialize_inferred_subdataproperty_axioms` — the inferred property-hierarchy
    closure (object: told + equivalent + inverse; data: told + equivalent).
  - `materialize_existential_successors` — a blank-node representation of named
    individuals' entailed existential successors (one row per entailed `a : ∃R.C`;
    *not* entailed ground triples — witnesses are model-relative).
- `rustdl.debug()` now returns a typed `Diagnosis` result object (attribute access +
  dict-compatible `Mapping`; `to_dict()` for JSON).

### Fixed

- **family inconsistency** is now detected (a consequence-based ABox-saturation
  pre-check) — the last open correctness gap.

[0.3.10]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.3.10

## [0.3.1] — 2026-06-05

### Added

- **Bundled example ontologies** for a zero-setup, offline demo:
  `rustdl.examples.pizza()`, `.sulo()`, `.sio()` return local paths to
  ontologies shipped *inside the wheel* (gzip-compressed, decompressed
  into a per-user cache dir on first use — no network, works behind a
  proxy / air-gapped). Companion `PIZZA_NS` / `SULO_NS` / `SIO_NS`
  namespace constants. `pizza()` is the SULO-aligned ontostart pizza
  (88 classes, classifies instantly and completely).

[0.3.1]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.3.1

## [0.3.0] — 2026-06-05

### Changed

- **Classification now bounds each subsumption test by default**
  (`pair_timeout_ms` / `per_pair_timeout_ms` defaults to **1000 ms**;
  previously unbounded). Pathological SROIQ ontologies (e.g. pizza) no
  longer hang by default. A timed-out pair is recorded as "not
  subsumed" — **sound** (never a false subsumption), but the result may
  be **incomplete**. Pass `0` for the complete, unbounded classification.
  1000 ms is the empirical knee on pizza: higher budgets buy no extra
  completeness (the remaining pairs are intractable at any reasonable
  bound) but cost proportionally more wall time.
- **Incompleteness is now surfaced loudly**, so a bounded run can't
  silently hand back a hierarchy missing real edges:
  - CLI `rustdl classify` prints a prominent `⚠ INCOMPLETE: N pair(s)
    exceeded the timeout …` warning to stderr when any pair times out.
  - Python `rustdl.classify` / `classify_bytes` emit an
    `IncompleteClassificationWarning` (filterable via the `warnings`
    module), and the `Classification` object exposes `.complete` (bool)
    and `.timed_out_pairs` (int).

### Added

- **CLI multi-format input.** `rustdl <cmd> file.{owx,owl,rdf}` now
  works — the reader is chosen by file extension (.owx → OWL/XML,
  .owl/.rdf → RDF/XML, .ofn/other → OWL Functional). Previously the CLI
  read OFN only; the Python bindings already auto-detected. Verified on
  the owlcs pizza ontology (RDF/XML) — 99 classes, 2 unsatisfiable
  (CheeseyVegetableTopping, IceCream), matching the canonical result.

## [0.2.2] — 2026-06-05

### Changed

- **PyO3 0.22 → 0.25.** Clears 35 build warnings: 28 from PyO3 0.22's
  macro-generated code tripping the `unsafe_op_in_unsafe_fn` lint
  (default-warn under Rust edition 2024) and 5 `gil-refs` cfg
  warnings — both fixed by PyO3's edition-2024-clean codegen. The only
  source change required was `get_type_bound::<T>()` →
  `get_type::<T>()`. `cargo build -p owl-dl-py` is now warning-free.
- Silenced 7 `dead_code` warnings on `ClashReason` (fields read only
  via the derived `Debug` impl for `RUSTDL_TRACE` output).

### CI

- **Linux aarch64 wheels now build on a native ARM runner**
  (`ubuntu-24.04-arm`) instead of QEMU emulation on an x86 host. Build
  time drops from ~50 min to ~4 min. QEMU setup step removed.

## [0.2.1] — 2026-06-05

### Changed

- **Python package documentation.** The `rustdl` PyPI page now ships a
  complete README: install, quick-start, full API reference (classify +
  Classification members, one-shot queries, inference materialization,
  exception hierarchy), and the soundness/coverage contract. The 0.2.0
  wheel shipped a four-line placeholder README; this release replaces it.
- Re-added the Linux aarch64 wheel to the release matrix (dropped in 0.2.0
  to speed up release-workflow iteration).

## [0.2.0] — 2026-06-04

### Added

- **Python bindings** (`rustdl` on PyPI). PyO3 + maturin. ABI3 wheel
  for Python 3.10/3.11/3.12/3.13. Top-level API one-to-one with the
  Rust public API (`classify`, `classify_bytes`, `is_consistent`,
  `is_class_satisfiable`, `is_subclass_of`, `is_instance_of`,
  `instances_of`, `realize`) plus inference materialization helpers
  (`materialize_inferred_subclass_axioms`,
  `materialize_inferred_class_assertions`). Auto-detects OFN/OWX/RDF-XML
  format from file extension. 5-platform wheel matrix (Linux x86_64 +
  aarch64, macOS x86_64 + arm64, Windows AMD64) + sdist. PyPI publish
  via trusted publisher (OIDC, no token in CI).
- New GitHub Actions workflows: `python-ci.yml` (PR/dispatch gate) and
  `release-python.yml` (cibuildwheel + maturin publish on `v*.*.*` tag).

### Deferred to roadmap

- owlready2 / omny integration (separate brainstorm queued).
- Black-box `rustdl.explain(path, sub, sup)` axiom-justifications.
- `rustdl.Reasoner(path)` stateful class for batch queries.
- Native pyhornedowl `Ontology` pass-through.
- See the spec at `docs/superpowers/specs/2026-06-04-python-bindings-design.md`
  for the full deferred-feature list.

## [0.1.0] — 2026-06-04

First tagged release. The engine is sound on every measured workload
and competitive (or winning) against HermiT and Konclude on most.

### Added

- Sound OWL 2 DL (SROIQ) classifier with hybrid saturation+tableau
  orchestrator.
- Hypertableau wedge accelerator (default engine since 2026-05-29).
- Per-class label heuristic (Phase 7) — sound non-subsumption pruner
  via per-class wedge satisfiability.
- Cache-deadline decoupling (Phase 8) — independent deadline for the
  label-cache build, so SROIQ classes needing a few hundred ms of
  wedge satisfiability no longer get cut off at NoVerdict.
- Horn-shortcircuit fast path (Phase 2b) — Horn-fragment ontologies
  dispatch straight to saturation, skipping the per-pair tableau loop.
- ABox consistency check (Phase A1) — seven sound clash patterns:
  direct-Bot assertion, disjoint types per individual, NegOPA vs OPA
  with role-hierarchy propagation, SameAs ∩ DifferentFrom (transitive
  via union-find), Functional + two distinct witnesses,
  Asymmetric / Irreflexive violations, domain/range disjointness.
- Datatype preprocessing (D1–D5) — sound under-approximation for data
  axioms not directly supported; recognized patterns derived as TBox
  axioms (Functional + DataMin, DataMin > DataMax, DataPropertyDomain
  inference, SubDataPropertyOf transitivity,
  intersection-equivalence propagation, integer-range facet
  intersection).
- 9-corpus closure-diff regression harness — FP=0 invariant gated
  against Konclude on every commit.

### Performance

Compared with the May 2026 baseline:

- **GALEN**: 445 s → **0.49 s** (now beats Konclude — 0.24× ratio).
- **notgalen**: 1168 s → **0.78 s** (now beats Konclude — 0.35× ratio).
- **alehif**: 2.28 s → **0.16 s** (0.08× Konclude).
- **ORE-10908**: 17× Konclude → **3.1×** (under the ≤5× target).
- **sio-stripped**: 4.3× absolute wall improvement (still 13.6×
  Konclude — out-of-EL fragment, timeout-bound; see dead-end §18).

### Known limitations

- Data-axiom patterns outside the D4/D5 recognizers are silently
  dropped (sound under-approximation; missed positives possible).
- `HasKey` not supported (errors at parse time).
- SWRL rules silently skipped.
- Role chains of length > 2 error at parse time.
- family-class workloads need ABox saturation (open scoping target
  per dead-end §21).
- ore-15672 has a 3-class intrinsic intractability cluster — sub-model
  caching is the only known path (multi-month research-engineering;
  dead-end §18).

### Dead-ends documented

21 entries in [`docs/hypertableau-dead-ends.md`](docs/hypertableau-dead-ends.md)
covering soundness traps, perf optimizations that didn't materialize,
and design decisions that recon ruled out before implementation. The
ledger is the canonical record of "we tried X; here's what killed it."

### Soundness contract

FP=0 vs Konclude verified on every release. The closure-diff tests in
[`crates/owl-dl-reasoner/tests/konclude_closure_diff.rs`](crates/owl-dl-reasoner/tests/konclude_closure_diff.rs)
are the soundness tripwire — any change that introduces a false-positive
subsumption fails CI.

[0.3.0]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.3.0
[0.2.2]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.2.2
[0.2.1]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.2.1
[0.2.0]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.2.0
[0.1.0]: https://github.com/MaastrichtU-IDS/rustdl/releases/tag/v0.1.0
