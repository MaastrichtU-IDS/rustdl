//! #650 probes, shared by the three `dkey_oneof_cross_datatype*` test binaries. Each case
//! carries `HermiT`'s answer (consistent or not, and the unsatisfiable classes), read from
//! `~/rustdl/sweeps/bugfix/650/{probes,fable/p}/*.h650`. Names starting `f_` are from the Fable
//! plan review of #650; `p*`/`g*`/`x*` hold a cross-datatype clash, `n*` hold none, `f1`-`f5`
//! and `f_g6`, `f_g18`-`f_g20` pin the other families.

/// One probe: name, functional-syntax source, `HermiT` inconsistent, `HermiT` unsat classes.
pub type Case = (&'static str, &'static str, bool, &'static [&'static str]);

pub const CASES: &[Case] = &[
    (
        "p1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float))
SubClassOf(:C DataHasValue(:d "1.0"^^xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p2",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer))
SubClassOf(:C DataHasValue(:d "1.0"^^xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p3",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.5"^^xsd:decimal))
SubClassOf(:C DataHasValue(:d "1.0"^^xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p4",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float))
SubClassOf(:C DataSomeValuesFrom(:d xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:float)
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("0.0"^^xsd:double)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p6",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p7",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:double))
SubClassOf(:C DataHasValue(:d "1"^^xsd:integer))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "p8",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("2.5"^^xsd:float))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("2.5"^^xsd:decimal)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "pab",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float))
DataPropertyAssertion(:d :a "1.0"^^xsd:double)
)"#,
        true,
        &[],
    ),
    (
        "n1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer))
SubClassOf(:C DataHasValue(:d "1.0"^^xsd:decimal))
)"#,
        false,
        &[],
    ),
    (
        "n2",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float))
SubClassOf(:C DataHasValue(:d "1.0"^^xsd:float))
)"#,
        false,
        &[],
    ),
    (
        "n3",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DatatypeRestriction(xsd:double xsd:minInclusive "0.0"^^xsd:double xsd:maxInclusive "5.0"^^xsd:double))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double)))
)"#,
        false,
        &[],
    ),
    (
        "n4",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "5"^^xsd:integer))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("2.0"^^xsd:decimal)))
)"#,
        false,
        &[],
    ),
    (
        "n5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float))
SubClassOf(:C DataHasValue(:e "1.0"^^xsd:double))
)"#,
        false,
        &[],
    ),
    (
        "n6",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("2.0"^^xsd:decimal "3.5"^^xsd:decimal)))
)"#,
        false,
        &[],
    ),
    (
        "nab",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer))
DataPropertyAssertion(:d :a "1.0"^^xsd:decimal)
)"#,
        false,
        &[],
    ),
    (
        "f1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("a"))
SubClassOf(:C DataHasValue(:d "1"^^xsd:integer))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f2",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("true"^^xsd:boolean))
SubClassOf(:C DataHasValue(:d "true"))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f3",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("2020-01-01T00:00:00"^^xsd:dateTime))
SubClassOf(:C DataHasValue(:d "1"^^xsd:integer))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f4",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer))
SubClassOf(:C DataHasValue(:d "true"^^xsd:boolean))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("http://x"^^xsd:anyURI))
SubClassOf(:C DataHasValue(:d "http://x"))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g2",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:decimal "2.0"^^xsd:decimal)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g3",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g4a",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
FunctionalDataProperty(:d) SubClassOf(:C ObjectIntersectionOf(DataHasValue(:d "1.0"^^xsd:float) DataHasValue(:d "1.0"^^xsd:double)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g4b",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
FunctionalDataProperty(:d) SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double))))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g4c",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C ObjectIntersectionOf(DataMaxCardinality(1 :d) DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:nonNegativeInteger) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g5b",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:nonNegativeInteger "2"^^xsd:byte)) SubClassOf(:C DataSomeValuesFrom(:d xsd:float))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g6",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d rdf:PlainLiteral) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g8a",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DatatypeRestriction(xsd:float xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive "0.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("0.0"^^xsd:double "-0.0"^^xsd:double)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g8b",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("-0.0"^^xsd:float)) SubClassOf(:C DataHasValue(:d "-0.0"^^xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g12",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) ClassAssertion(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) :a)
)"#,
        true,
        &[],
    ),
    (
        "f_g13",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataPropertyAssertion(:d :a "1"^^xsd:integer)
)"#,
        true,
        &[],
    ),
    (
        "f_g14",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
FunctionalDataProperty(:d) DataPropertyAssertion(:d :a "1.0"^^xsd:float) ClassAssertion(DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)) :a)
)"#,
        true,
        &[],
    ),
    (
        "f_g15",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubDataPropertyOf(:e :d) DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataHasValue(:e "1.0"^^xsd:double))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g16",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C DataAllValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float))) SubClassOf(:D ObjectIntersectionOf(:C DataMinCardinality(1 :d xsd:double)))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_g17",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C DataAllValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float))) SubClassOf(:D ObjectIntersectionOf(:C DataMinCardinality(1 :d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double))))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_g18",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("2001-01-01T00:00:00"^^xsd:dateTime)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g19",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("a" "b")))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_g20",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("true"^^xsd:boolean)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_x4",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataMinCardinality(1 :d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
)"#,
        false,
        &["http://ex.org/t#C"],
    ),
    (
        "f_x5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataPropertyDomain(:e :C) SubDataPropertyOf(:e :d) DataPropertyRange(:e xsd:double) SubClassOf(:D DataSomeValuesFrom(:e rdfs:Literal))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_x5c",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:float) DataPropertyDomain(:e :C) SubDataPropertyOf(:e :d) DataPropertyRange(:e xsd:double) SubClassOf(:D DataSomeValuesFrom(:e rdfs:Literal))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_x6",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataPropertyRange(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)) SubClassOf(:D DataMinCardinality(1 :d))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_x6c",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:float) DataPropertyRange(:d xsd:double) SubClassOf(:D DataMinCardinality(1 :d))
)"#,
        false,
        &["http://ex.org/t#D"],
    ),
    (
        "f_x7",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataPropertyRange(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)) DataPropertyAssertion(:d :a "x")
)"#,
        true,
        &[],
    ),
    (
        "f_x7c",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:float) DataPropertyRange(:d xsd:double) DataPropertyAssertion(:d :a "x")
)"#,
        true,
        &[],
    ),
    (
        "f_r1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:mx)) Declaration(Class(:R)) Declaration(Class(:S)) Declaration(Class(:I)) Declaration(Class(:F))
EquivalentClasses(:R ObjectIntersectionOf(ObjectUnionOf(ObjectIntersectionOf(DataAllValuesFrom(:mx DataOneOf("1.0"^^xsd:double)) DataExactCardinality(1 :mx xsd:double)) ObjectIntersectionOf(DataAllValuesFrom(:mx DataOneOf("1"^^xsd:integer)) DataExactCardinality(1 :mx xsd:integer))) :S))
EquivalentClasses(:I ObjectIntersectionOf(:S DataHasValue(:mx "1"^^xsd:integer) DataMaxCardinality(1 :mx)))
EquivalentClasses(:F ObjectIntersectionOf(:R DataSomeValuesFrom(:mx xsd:double) DataSomeValuesFrom(:mx xsd:integer)))
)"#,
        false,
        &["http://ex.org/t#F"],
    ),
    (
        "f_n1",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer)) SubClassOf(:C DataHasValue(:d "1.0"^^xsd:decimal))
)"#,
        false,
        &[],
    ),
    (
        "f_n2",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:decimal "2.5"^^xsd:decimal)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "7"^^xsd:integer)))
)"#,
        false,
        &[],
    ),
    (
        "f_n3",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataHasValue(:d "1"^^xsd:float))
)"#,
        false,
        &[],
    ),
    (
        "f_n4",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataHasValue(:e "1.0"^^xsd:double))
)"#,
        false,
        &[],
    ),
    (
        "f_n5",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double))))
)"#,
        false,
        &[],
    ),
    (
        "f_n6",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataUnionOf(xsd:float xsd:double)) SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)))
)"#,
        false,
        &[],
    ),
    (
        "f_n7",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "1.0"^^xsd:double)) SubClassOf(:C DataHasValue(:d "1.0"^^xsd:double))
)"#,
        false,
        &[],
    ),
    (
        "f_n8",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C ObjectIntersectionOf(DataMaxCardinality(2 :d) DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))))
)"#,
        false,
        &[],
    ),
    (
        "f_n9",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataComplementOf(DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float))) SubClassOf(:C DataHasValue(:d "1.0"^^xsd:double))
)"#,
        false,
        &[],
    ),
    (
        "f_n10",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:decimal xsd:minInclusive "0.5"^^xsd:decimal)))
)"#,
        false,
        &[],
    ),
    (
        "f_n11",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) SubClassOf(:C DataHasValue(:d "1"^^xsd:decimal))
)"#,
        false,
        &[],
    ),
    (
        "f_n12",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
FunctionalDataProperty(:d) SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("2.0"^^xsd:decimal "3.5"^^xsd:decimal))))
)"#,
        false,
        &[],
    ),
    (
        "f_n13",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:int "2"^^xsd:long)) SubClassOf(:C DataHasValue(:d "1"^^xsd:unsignedByte))
)"#,
        false,
        &[],
    ),
    (
        "f_n14",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) SubClassOf(:C DataSomeValuesFrom(:d DataComplementOf(xsd:double)))
)"#,
        false,
        &[],
    ),
    (
        "f_n15",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float))) SubClassOf(:D DataSomeValuesFrom(:d DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)))
)"#,
        false,
        &[],
    ),
    (
        "f_n16",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DataPropertyRange(:e DataOneOf("1.0"^^xsd:double "2.0"^^xsd:double)) SubClassOf(:C ObjectIntersectionOf(DataHasValue(:d "1.0"^^xsd:float) DataHasValue(:e "1.0"^^xsd:double)))
)"#,
        false,
        &[],
    ),
    (
        "f_n17",
        r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1.0"^^xsd:float "2.0"^^xsd:float)) DisjointClasses(:C DataSomeValuesFrom(:d xsd:double)) SubClassOf(:D :C)
)"#,
        false,
        &[],
    ),
];
