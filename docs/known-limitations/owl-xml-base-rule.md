# OWL/XML: how `xml:base` is applied

**Status:** by design (#847, #854). Differences from the OWL API are listed below.

`owl_dl_core::owx::read_owx` appends a relative reference or prefix namespace to the
base in scope. This is string concatenation, not RFC 3986 resolution. It is what
horned-owl does for the root base and what the OWL API does for every base, because its
writer shortens an IRI by cutting the base off as a string. With base
`http://ex.org/o`, `u/A` means `http://ex.org/ou/A`.

- An inner `xml:base` with a scheme replaces the outer base.
- A relative inner `xml:base` is resolved against its parent base, as XML Base says.
  Here we differ from the OWL API, which uses the relative base as it is and returns
  relative IRIs such as `sub#A`. Without an absolute parent, a reference that needs such
  a base is an error.
- Without any base, `#A` is appended to the ontology IRI, and other relative references
  to the default namespace. This includes references with a colon in a later part, such
  as `a/b:c`. The OWL API uses the document's
  own location instead, which the reader does not know.
- The OWL API can also give a reference the IRI that the same text had under an earlier
  base in the document. We do not follow it (`owx-rule/entity-iri.owx`).

## DTDs

Internal general entities that hold text, as Protégé and the OWL API write them, work in
values and in namespace declarations. The XML parser used here
(roxmltree) does not process some other DTD features as the XML specification says.
Reading on would give a wrong IRI, so these are errors that begin with
`unsupported DTD feature`:

- markup in an entity: any `<` in the declared value of an internal general entity, used
  or not. This covers elements, comments, CDATA sections and processing instructions;
- a parameter entity reference (`%name;`) outside comments and processing instructions;
- an `ATTLIST` with a default or `#FIXED` value, or with a type other than `CDATA`;
- in an entity declaration, a character reference to `&`, `<` or a carriage return
  (`&#38;`, `&#60;`, `&#13;`). Write `&amp;` or `&lt;` instead;
- an internal entity declared again after an external one of the same name;
- `>` inside a quoted string in an `ELEMENT` or `NOTATION` declaration.

A redeclaration of `amp`, `lt`, `gt`, `quot` or `apos` is ignored, since these always have
their standard meaning. An external DTD is never read. A reference to an entity that only
such a file declares, or to an external entity, is an error. So is an attribute value
that takes `<` from an entity.

## Other limits

Text that is not well-formed XML is an error. This includes raw control characters in a
literal, which the OWL API can write although XML does not allow them. Remove or replace
the character first.

`IRI=":z"` is read as an abbreviated IRI when a default prefix is declared, as horned-owl
does. The OWL API can write this for an IRI that is the ontology IRI followed by `:z`.

A document that grows past 64 MiB and past 100 times its own size, through entities or
long nested bases, is an error too.
