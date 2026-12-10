# Class expressions nested more than 30,000 levels deep are refused

**Status:** accepted (#699). Signalled: a clean error naming the depth and the limit.

rustdl refuses an ontology in which a class expression or data range is nested more than
`RUSTDL_MAX_NESTING` levels deep (default 30,000), with `ConversionError::TooDeep`: the CLI
exits 1 with `a class expression is nested N levels deep, more than the limit of 30000 (set
RUSTDL_MAX_NESTING to raise it)`, Python raises `ParseError`, and the library returns the
error. Depth counts constructors on the deepest path (`owl_dl_core::nesting::component_depth`):
`∃r.∃r.B` is 2 deep. The deepest expression in the 1,920-file ORE pool is 206 levels.

Before #699 a deep expression aborted the process with a stack overflow (exit 134), at about
500 levels on a 1 MiB stack (the Windows main thread) and about 4,500 on 8 MiB. After #706
ran the CLI on a thread sized from the input, the CLI overflowed at 32,000 levels on a mixed
`¬∀¬`/`⊔`/`⊓` chain and at 34,000 on an `∃` chain (8 MiB, release, bisected in steps of
2,000). The default sits just below that, so it refuses nothing the CLI used to answer.

## What is covered

Up to the limit, these answer on a 1 MiB caller stack. The tests are
`crates/owl-dl-cli/tests/deep_nesting_cli.rs`, `crates/owl-dl-reasoner/tests/deep_nesting.rs`,
`crates/owl-dl-reasoner/tests/deep_nesting_lowered.rs` and
`crates/owl-dl-py/tests/python/test_deep_nesting.py`. A debug build is slow at 30,000 levels,
so CI runs `sat` on every shape (and hard-deadline `classify`, and the library's `sat` and
`consistent`) at the default limit, and the full matrix of commands and entry points under
`RUSTDL_MAX_NESTING=2000`. The full matrix at the default limit is an ignored pre-release
check (see `docs/releases/RELEASE-PROCESS.md`):
`cargo test --release -p owl-dl-reasoner -p owl-dl-cli --test deep_nesting --test deep_nesting_cli -- --ignored`.

- **The CLI**, every command, parsing included: it runs on a thread sized from the input,
  and `classify` under `RUSTDL_HARD_GLOBAL_DEADLINE=1` parses on a worker sized the same way.
- **Python**: parsing runs on a stack sized from the input; the parsed ontology is dropped on
  one sized for its depth; justifications and repairs are computed, rendered and dropped on
  one too.
- **The library**, given an already-built ontology: the reasoning entry points, and the ones
  that copy or rebuild the input's axioms (justifications, repairs, laconic justifications,
  diagnosis, class-expression queries, `nonsimple_encode_ofn`) size their own stack or refuse
  past the limit before copying.

## Raising it

`RUSTDL_MAX_NESTING=N` accepts deeper input. Conversion runs on a stack of 8 KiB per level,
and the passes after it grow their stack on the heap as they need it, so in those a higher
limit costs memory (reserved, mostly untouched) rather than an abort. The readers are the
exception: the CLI and Python parse on a stack of `clamp(64 MiB, 64 × input bytes, 1 GiB)`,
enough for any nesting in an input up to 16 MB, and one single expression deeper than that can
still overflow a reader.

If a new stack cannot be mapped (an address-space limit such as `ulimit -v`),
`owl_dl_core::nesting::with_stack` retries with half the size down to 1 MiB, then runs on the
current stack. On input deep enough to need the stack it asked for, that run can still
overflow. The failed attempts print `stacker`'s panic message to stderr.

## Residuals

- **A library caller parses, builds and drops on its own stack.** horned-owl's readers, the
  derived `Hash` that inserting a component into a `SetOntology` runs, and the derived `Drop`
  recurse once per level. So do the results that hold the input's axioms (a `Justification`,
  a `Repair`). A caller handling deep input should parse, build and drop on a large stack:
  `owl_dl_core::nesting::with_stack(owl_dl_core::nesting::parse_stack_bytes(len), …)` to
  parse, `with_stack_for_depth(depth, …)` to drop. `PreparedJustifier::nesting_depth` gives
  the depth.
- **quick-xml counts XML element depth in a `u16`.** Past 65,535 nested elements (an OWL/XML
  or nested RDF/XML expression far past the limit) a debug build panics with "attempt to add
  with overflow"; a release build wraps and refuses the file cleanly (checked at 100,000).
- **Deep RDF/XML is slow.** horned-owl's RDF/XML reader takes time quadratic in the nesting:
  about 4 CPU-s at 5,000 levels, 88 at 20,000, over 300 at 50,000 (release). The error comes
  only after the parse.
- **Nested data ranges are dropped** by conversion beyond the shallow forms it lowers, at any
  depth, and signalled in `dropped` (unchanged by #699). `A ⊑ ∃d.¬¬¬xsd:integer` with `d`'s
  range `xsd:integer` reads satisfiable, where the true answer is unsatisfiable.
- **The tableau's decision-depth cap** cuts some pairs of a deep non-EL expression; on a deep
  `¬∀¬`/`⊔`/`⊓` chain `classify` can report `depth_capped_pairs` and `incomplete: true` (as on
  main from about 2,000 levels), while `sat` answers.
- **Deep chains are slow in places, as before #699**: `sat` and `explain` on the 30,000-level
  mixed chain take about 21 CPU-s and `disjoint` on the `∃` chain about 15 (release);
  `prove`'s proof grows about as n^2.6 (12 CPU-s at 1,000 levels).
