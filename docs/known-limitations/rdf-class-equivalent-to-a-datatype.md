# RDF/XML: a class equivalent to a datatype is read as a class axiom

**Status:** open. Not signalled.

`:A a owl:Class ; owl:equivalentClass xsd:integer` is not OWL 2 DL. The RDF/XML reader takes the
kind from the declared subject and reads `EquivalentClasses(:A xsd:integer)`, with a class named
`xsd:integer`, and nothing in `dropped`. If `:A` is an `rdfs:Class` or has no type, the axiom is
left out and counted instead (#775).
