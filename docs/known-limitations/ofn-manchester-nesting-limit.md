# OFN and Manchester input nested more than 128 levels deep is refused

**Status:** accepted (#698). Signalled: a parse error with a hint.

horned-owl 7's OFN and Manchester readers refuse a class expression, data range or
annotation nested more than 128 levels deep. The limit is a constant in horned-owl
(`MAX_NESTING`), not a `ParserConfiguration` option, so rustdl cannot raise it. It guards
the readers' own recursion: the constant's doc comment sizes it for a debug build on a 2 MiB
thread stack. A release build of the OFN reader with the limit removed reads about 12,000
levels on an 8 MiB stack and about 3,000 on a 2 MiB one. horned-owl 4–6 had no such limit.

## What is signalled

The parse fails loudly: `rustdl` exits 1 with horned-owl's message (`nested more than 128
levels deep`, with line and column) and a hint naming the formats without the limit.
Python's `ParseError` carries the same hint. Nothing is answered, so no answer is wrong.

## What it affects

In the 1,920-file ORE pool and the curated set, one file: `ore_ont_15687` (the AURA /
Project Halo biology KB), where one `SubClassOf` nests 206 levels deep. The next deepest file
nests 16 levels. That file never had an answer: under horned-owl 4 (before #697) and with
the limit removed alike, `classify` does not finish in 300 s and `consistent` not in 120 s.
So #697 turned a timeout into a parse error, and no answer was lost.

## What to do

Convert the file to OWL/XML or RDF/XML (e.g. `robot convert --input f.ofn --format owx
--output f.owx`). Their readers have no nesting limit. rustdl's own limit then applies
(#699): up to 30,000 levels by default (`RUSTDL_MAX_NESTING` changes it) on any stack, and a
clean error beyond it (`a class expression is nested N levels deep, more than the limit of
30000`), in the CLI, the library and Python alike.

## Not done

A configurable limit needs a horned-owl change (a draft is kept, not posted); a fork of
horned-owl is not an option, since `[patch]` does not reach the published crates.
