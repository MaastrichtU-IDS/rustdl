# Rules: a data property atom on a named individual is a syntax error

**Status:** open. The command stops with an error, so nothing is answered wrongly.

In functional syntax, a data property atom of a SWRL rule cannot have a named individual as its
subject:

```
DLSafeRule(Body(DataPropertyAtom(:p :a "1"^^xsd:integer)) Head(ClassAtom(:C :a)))
```

This is valid OWL, but the parser stops with `syntax error ... in DataPropertyAtom: expected quoted
string`, and the whole file is refused. It happens in the body and in the head, and also when the
value is a variable. With a variable as the subject, `DataPropertyAtom(:p Variable(<urn:swrl#x>)
"1"^^xsd:integer)`, the file is read.
