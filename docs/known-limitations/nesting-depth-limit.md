# Class expressions nested more than 5,000 levels deep are refused

**Status:** accepted (#699). Signalled: a clean error naming the depth and the limit.

rustdl refuses an ontology in which a class expression or data range is nested more than
`RUSTDL_MAX_NESTING` levels deep (default 5,000), with `ConversionError::TooDeep`: the CLI
exits 1 with `a class expression is nested N levels deep, more than the limit of 5000 (set
RUSTDL_MAX_NESTING to raise it)`, Python raises `ParseError`, and the library returns the
error. Depth counts constructors on the deepest path (`owl_dl_core::nesting::component_depth`):
`∃r.∃r.B` is 2 deep. The deepest expression in the 1,920-file ORE pool is 206 levels.

Before #699 a deep expression aborted the process with a stack overflow (exit 134), at about
500 levels on a 1 MiB stack (the Windows main thread) and about 4,500 on 8 MiB. The limit is
the line below which every depth answers, on any stack; see the #699 CHANGELOG entry for how.

## Raising it

`RUSTDL_MAX_NESTING=N` accepts deeper input. Every pass beyond the readers grows its stack on
the heap as needed, so a higher limit costs memory, not an abort. The readers do not: the CLI
and Python parse on a stack of `clamp(64 MiB, 64 × input bytes, 1 GiB)`, enough for any
nesting in an input up to 16 MB; one single expression deeper than that can still overflow a
reader.

## Residuals

- **A library caller parses on its own stack.** horned-owl's readers, and the derived `Hash`
  that inserting a component into a `SetOntology` runs, recurse once per level. A caller that
  parses or builds deep input should do it on a large stack (e.g.
  `owl_dl_core::nesting::with_stack(owl_dl_core::nesting::parse_stack_bytes(len), …)`);
  everything rustdl does with the ontology afterwards is safe on a 1 MiB thread.
- **Deep RDF/XML is slow.** horned-owl's RDF/XML reader takes time quadratic in the nesting:
  about 4 CPU-s at 5,000 levels, 88 at 20,000, over 300 at 50,000 (release). The error comes
  only after the parse.
- **Nested data ranges are dropped** by conversion beyond the shallow forms it lowers, at any
  depth, and signalled in `dropped` (unchanged by #699).
- **The tableau's decision-depth cap** cuts some pairs of a deep non-EL expression; on a
  5,000-level `¬∀¬`/`⊔`/`⊓` chain `classify` reports `depth_capped_pairs: 1` and
  `incomplete: true` (as on main from about 2,000 levels), while `sat` answers.
- **`prove` is slow on deep chains**: its proof grows about as n^2.6 (12 CPU-s at 1,000 levels),
  as before.
