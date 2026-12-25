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
- Without any base, `#A` is appended to the ontology IRI. The OWL API uses the document's
  own location instead, which the reader does not know.
- The OWL API can also give a reference the IRI that the same text had under an earlier
  base in the document. We do not follow it (`owx-rule/entity-iri.owx`).

An element that comes from a DTD entity, and a namespace declaration that uses one, are
errors.
