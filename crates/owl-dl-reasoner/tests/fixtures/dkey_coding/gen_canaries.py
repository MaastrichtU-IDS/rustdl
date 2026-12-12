#!/usr/bin/env python3
"""Generate the dkey_coding canaries. Name prefix = expected verdict:
neg_* consistent, pos_* inconsistent, unsat_* consistent with :C unsatisfiable."""
import sys, pathlib
D = pathlib.Path(sys.argv[1])
H = ('Prefix(:=<http://e#>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n'
     'Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)\n'
     'Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<http://e/o>\n'
     'Declaration(Class(:C)) Declaration(Class(:D))\n'
     'Declaration(DataProperty(:p)) Declaration(DataProperty(:q)) Declaration(DataProperty(:f))\n'
     'Declaration(DataProperty(:p1)) Declaration(DataProperty(:p2))\n'
     'Declaration(ObjectProperty(:r))\n'
     'Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))\n'
     'Declaration(NamedIndividual(:c)) Declaration(NamedIndividual(:d))\n')
# Padding: other individuals' values on the same functional properties, so every
# component holds a family of several distinct single values (coded at code_min=0,
# and at the default threshold of 64 in the *_wide cases).
def pad(prop, n, dt="xsd:string", start=0):
    out = []
    for i in range(start, start + n):
        out.append(f"Declaration(NamedIndividual(:z{prop}{i}))")
        v = {"xsd:string": f'"v{i}"', "lang": f'"v{i}"@en', "xsd:anyURI": f'"http://v/{i}"^^xsd:anyURI'}[dt]
        out.append(f"DataPropertyAssertion(:{prop} :z{prop}{i} {v})")
    return "\n".join(out) + "\n"
FP = "FunctionalDataProperty(:p)\n"
C = {
 # ── negatives: consistent ──
 "neg_functional_distinct_subjects": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :b "y")\n',
 "neg_functional_same_value_twice": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "x"^^xsd:string)\n',
 "neg_functional_lang_tag_case": FP + pad("p", 6, "lang") + 'DataPropertyAssertion(:p :a "x"@en) DataPropertyAssertion(:p :a "x"@EN)\n',
 "neg_int_decimal_same_value": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "1"^^xsd:integer) DataPropertyAssertion(:p :a "1.0"^^xsd:decimal) DataPropertyAssertion(:p :b "s")\n',
 "neg_max_cardinality_two": "SubClassOf(:C DataMaxCardinality(2 :p))\n" + pad("p", 6) + 'ClassAssertion(:C :a) DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "y")\n',
 "neg_sameas_different_properties": FP + "FunctionalDataProperty(:q)\n" + pad("p", 6) + pad("q", 6) + 'SameIndividual(:a :b) DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:q :b "y")\n',
 "neg_oneof_range_member": FP + pad("p", 6) + 'DataPropertyRange(:p DataUnionOf(DataOneOf("x" "y") DataOneOf(' + " ".join(f'"v{i}"' for i in range(6)) + ')))\nDataPropertyAssertion(:p :a "x")\n',
 "neg_functional_wide": FP + pad("p", 100) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :b "y")\n',
 "neg_subjects_share_value": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :b "x") SameIndividual(:a :b)\n',
 # ── positives: inconsistent ──
 # A multi-value key (the range) against a coded single value: the pairwise remainder.
 "pos_oneof_range_nonmember": FP + pad("p", 6) + 'DataPropertyRange(:p DataUnionOf(DataOneOf("y" "w") DataOneOf(' + " ".join(f'"v{i}"' for i in range(6)) + ')))\nDataPropertyAssertion(:p :a "x")\n',
 "pos_functional_two_values": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "y")\n',
 "pos_functional_wide": FP + pad("p", 100) + 'DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "y")\n',
 "pos_sameas_merge": FP + pad("p", 6) + 'SameIndividual(:a :b) DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :b "y")\n',
 "pos_functional_object_merge": FP + "FunctionalObjectProperty(:r)\n" + pad("p", 6) + 'ObjectPropertyAssertion(:r :a :c) ObjectPropertyAssertion(:r :a :d) DataPropertyAssertion(:p :c "x") DataPropertyAssertion(:p :d "y")\n',
 "pos_functional_super": "FunctionalDataProperty(:f) SubDataPropertyOf(:p1 :f) SubDataPropertyOf(:p2 :f)\n" + pad("p1", 6) + pad("p2", 6, start=6) + 'DataPropertyAssertion(:p1 :a "x") DataPropertyAssertion(:p2 :a "y")\n',
 "pos_max_cardinality_one": "SubClassOf(:C DataMaxCardinality(1 :p))\n" + pad("p", 6) + 'ClassAssertion(:C :a) DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "y")\n',
 "pos_exact_cardinality_one": "SubClassOf(:C DataExactCardinality(1 :p))\n" + pad("p", 6) + 'ClassAssertion(:C :a) DataPropertyAssertion(:p :a "x") DataPropertyAssertion(:p :a "y")\n',
 "pos_lang_distinct_tags": FP + pad("p", 6, "lang") + 'DataPropertyAssertion(:p :a "x"@en) DataPropertyAssertion(:p :a "x"@fr)\n',
 "pos_anyuri_two_values": FP + pad("p", 6, "xsd:anyURI") + 'DataPropertyAssertion(:p :a "http://x"^^xsd:anyURI) DataPropertyAssertion(:p :a "http://y"^^xsd:anyURI)\n',
 "pos_boolean_two_values": FP + 'DataPropertyAssertion(:p :a "true"^^xsd:boolean) DataPropertyAssertion(:p :a "false"^^xsd:boolean) DataPropertyAssertion(:p :b "true"^^xsd:boolean)\n',
 "pos_mixed_int_string": FP + pad("p", 6) + 'DataPropertyAssertion(:p :a "1"^^xsd:integer) DataPropertyAssertion(:p :a "x")\n',
 "pos_string_on_anyuri_range": 'DataPropertyRange(:p xsd:anyURI)\n' + pad("p", 6, "xsd:anyURI") + 'DataPropertyAssertion(:p :a "s"^^xsd:string)\n',
 # ── TBox: consistent, :C unsatisfiable, :D satisfiable ──
 "unsat_tbox_two_values": FP + pad("p", 6) + 'SubClassOf(:C ObjectIntersectionOf(DataHasValue(:p "x") DataHasValue(:p "y")))\nSubClassOf(:D DataHasValue(:p "x"))\n',
}
for k, v in C.items():
    (D / f"{k}.ofn").write_text(H + v + ")\n")
print(len(C))
