//! #589 D: the case-split detector keeps only the keys a value-level split can matter for
//! (`SplitRelevance` in `owl-dl-core`'s `convert.rs`). These pin the refinement's two sides.
//!
//! - **Must stay flagged:** shapes from the Fable review of the D plan, each one a way a
//!   too-eager filter loses a real risk: a generator hidden in a domain or range, a merge on
//!   an ancestor property, a complemented range, a negative `∀`, the top data property, an
//!   axiom the walk does not model, a walk memoised on the concept alone, the zero
//!   range `[0, 0]` that is two values (#640), and counting.
//! - **Un-flagged:** shapes no split can matter for. Each also asserts rustdl's answer
//!   equals `HermiT`'s (`~/rustdl/sweeps/bugfix/589/D/probes/*.wb.her`).
//! - **#645:** the counting and disjoint-property shapes stay uncertified.
#![allow(clippy::unwrap_used)]

use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

const C: &str = "http://ex.org/t#C";
const E: &str = "http://ex.org/t#E";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
const F: &str = "http://ex.org/t#F";

fn classify(src: &str) -> owl_dl_reasoner::Classification {
    let o: SetOntology<RcStr> = read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0;
    owl_dl_reasoner::classify(&o).unwrap()
}

fn consistent(src: &str) -> bool {
    let o: SetOntology<RcStr> = read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .unwrap()
        .0;
    owl_dl_reasoner::is_consistent(&o).unwrap()
}

/// `(data_case_split_risk, completeness_guaranteed)`.
fn flagged(src: &str) -> (bool, bool) {
    let c = classify(src);
    (c.stats().data_case_split_risk, c.completeness_guaranteed())
}

/// A body under the header of the Fable #648 canaries (`d`, `e` data properties; `C`, `E`,
/// `F` classes; individual `a`).
fn flagged_body(body: &str) -> bool {
    let src = format!(
        "Prefix(:=<http://ex.org/t#>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)\n\
         Ontology(<http://ex.org/t>\nDeclaration(DataProperty(:d)) Declaration(DataProperty(:e)) \
         Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) \
         Declaration(NamedIndividual(:a))\n{body}\n)"
    );
    classify(&src).stats().data_case_split_risk
}

const K12: &str = r#"DataOneOf("1"^^xsd:integer "2"^^xsd:integer)"#;
const ONE: &str = r#""1"^^xsd:integer"#;
const TWO: &str = r#""2"^^xsd:integer"#;

// ── Must stay flagged. ──

/// a data domain hides the generator `∃d.{1,2}` (Fable review of the D plan). `HermiT`: `C ⊑ E`.
#[test]
fn dom_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyDomain(:e DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C DataHasValue(:e "x"))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "dom");
}

/// `dom` with `{1,2}` also read on `d`, so the key is seen without the domain: only walking
/// the domain filler finds the generator (otherwise the fail-closed backstop would keep an
/// unseen key). `HermiT`: `C ⊑ E` and `C ⊑ F`.
#[test]
fn dom_seen_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyDomain(:e DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C DataHasValue(:e "x"))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
SubClassOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) :F)
)"#;
    assert_eq!(flagged(src), (true, false), "dom_seen");
}

/// an object-property domain hides the generator. Same reading as `dom`.
#[test]
fn dom2_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
Declaration(ObjectProperty(:r)) ObjectPropertyDomain(:r DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C ObjectSomeValuesFrom(:r :F))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "dom2");
}

/// the `dom` generator, reached from a `∃e.xsd:string` successor.
#[test]
fn dom3_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyDomain(:e DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C DataSomeValuesFrom(:e xsd:string))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "dom3");
}

/// an object-property range hides the generator.
#[test]
fn rng_obj_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
Declaration(ObjectProperty(:r)) ObjectPropertyRange(:r DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C ObjectSomeValuesFrom(:r :F))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
SubClassOf(ObjectSomeValuesFrom(:r :E) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "rng_obj");
}

/// a read on the sub-property `d` while the super `e` is functional: the merge joins the successors, so no directed rule is sound. `HermiT`: `C ⊑ E`.
#[test]
fn subread_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubDataPropertyOf(:d :e) FunctionalDataProperty(:e)
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:e DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) DataSomeValuesFrom(:d xsd:integer)))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "subread");
}

/// as `subread`, with `≤1 e` in place of the functional axiom.
#[test]
fn subread_max_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubDataPropertyOf(:d :e)
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:e DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) DataMinCardinality(1 :d) DataMaxCardinality(1 :e)))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "subread_max");
}

/// two sibling properties under a functional `s` meet at 2. `HermiT`: `C ⊑ E`.
#[test]
fn supfun_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
Declaration(DataProperty(:s)) SubDataPropertyOf(:d :s) SubDataPropertyOf(:e :s) FunctionalDataProperty(:s)
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)) DataSomeValuesFrom(:e DatatypeRestriction(xsd:integer xsd:minInclusive "2"^^xsd:integer xsd:maxInclusive "3"^^xsd:integer))))
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "supfun");
}

/// a complemented range narrows `∃d.{1,2}` to `{2}`.
#[test]
fn rngcomp_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataComplementOf(DataOneOf("1"^^xsd:integer)))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "rngcomp");
}

/// a negative `∀` is a generator of a successor outside `{1,2}`. `HermiT`: `E ≡ ⊤`.
#[test]
fn negall_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubClassOf(DataAllValuesFrom(:d DataComplementOf(DataOneOf("1"^^xsd:integer "2"^^xsd:integer))) :E)
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
SubClassOf(:F ObjectComplementOf(:E))
)"#;
    assert_eq!(flagged(src), (true, false), "negall");
}

/// `≤1 owl:topDataProperty` merges successors of unrelated properties.
#[test]
fn topfun_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)) DataSomeValuesFrom(:e DatatypeRestriction(xsd:integer xsd:minInclusive "2"^^xsd:integer xsd:maxInclusive "3"^^xsd:integer)) DataMaxCardinality(1 owl:topDataProperty)))
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "topfun");
}

/// `DisjointDataProperties` (an axiom the walk does not model): `C` is unsatisfiable.
#[test]
fn disjp_tbox_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
DisjointDataProperties(:d :e)
SubClassOf(:C ObjectIntersectionOf(DataHasValue(:d "1"^^xsd:integer) DataHasValue(:d "2"^^xsd:integer) DataSomeValuesFrom(:e DataOneOf("1"^^xsd:integer "2"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "disjp_tbox");
}

/// `∃d.{1}` and `∃d.{2}` are each a pinned generator and a negative read: interning shares the concept, so a walk memoised on the concept alone loses the reads. `C ⊑ E` is entailed.
#[test]
fn memo_real_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)))
SubClassOf(:F DataHasValue(:d "1"^^xsd:integer))
SubClassOf(:G DataHasValue(:d "2"^^xsd:integer))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "memo_real");
}

/// one concept `∃d.[1,2]` is both the only unpinned generator and the only negative read. A walk memoised on the concept alone keeps one of the two, in either axiom order, and un-flags. Pins the walk, not a miss.
#[test]
fn memo_z_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)))
SubClassOf(DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)) :E)
SubClassOf(:F DataHasValue(:d "1"^^xsd:integer))
)"#;
    assert_eq!(flagged(src), (true, false), "memo_z");
}

/// the degenerate range `float[0, 0]` holds both zeros since #640, so `∃d.[0, 0]` does not
/// pin, and its cover by `hasValue(d, +0)` and `hasValue(d, -0)` needs the split (the #590
/// residual). `HermiT`: `C ⊑ E`.
#[test]
fn zero_range_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:float xsd:minInclusive "0.0"^^xsd:float xsd:maxInclusive "0.0"^^xsd:float)))
SubClassOf(DataHasValue(:d "0.0"^^xsd:float) :E)
SubClassOf(DataHasValue(:d "-0.0"^^xsd:float) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "zero_range");
}

/// counting: `≥3 d.{1,2}` needs three distinct values, outside the one-node argument (#645). Flagged through the `{1,2}` / `{2,3,4}` overlap, kept by the counting clause.
#[test]
fn cnt_enum_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubClassOf(:C DataMinCardinality(3 :d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:F DataSomeValuesFrom(:e DataOneOf("2"^^xsd:integer "3"^^xsd:integer "4"^^xsd:integer)))
)"#;
    assert_eq!(flagged(src), (true, false), "cnt_enum");
}

/// over-flagged on purpose: the generator is on the super `e`, the reads on the sub `d`, so nothing is entailed, but components are undirected (see `subread`).
#[test]
fn subread_safe_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubDataPropertyOf(:d :e)
SubClassOf(:C DataSomeValuesFrom(:e DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "subread_safe");
}

/// merge only: a functional `d` with `{1,3}`, `{3,5}`, `{1,5}`, which meet pairwise and are jointly empty. `HermiT`: `C` unsatisfiable.
#[test]
fn fun_triple_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
FunctionalDataProperty(:d)
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("3"^^xsd:integer "5"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "5"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "fun_triple");
}

/// as `fun_triple`, with `≤1 d` (a positive `Max`). `HermiT`: `C` unsatisfiable.
#[test]
fn maxone_triple_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C ObjectIntersectionOf(DataMaxCardinality(1 :d) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("3"^^xsd:integer "5"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "5"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "maxone_triple");
}

/// as `fun_triple`, with `¬(≥2 d)` (a negative `Min`, NNF `≤1 d`). `HermiT`: `C` unsatisfiable.
#[test]
fn negmin_triple_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C ObjectIntersectionOf(ObjectComplementOf(DataMinCardinality(2 :d)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("3"^^xsd:integer "5"^^xsd:integer)) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "5"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "negmin_triple");
}

/// broadcast only: a range `{1,3}` and `∀d.{1,5}` against `∃d.{3,5}`. `HermiT`: `C` unsatisfiable.
#[test]
fn bcast_triple_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("3"^^xsd:integer "5"^^xsd:integer)) DataAllValuesFrom(:d DataOneOf("1"^^xsd:integer "5"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "bcast_triple");
}

/// the generator on the sub `d`, the reads on the super `e`: the role union is what joins them. `HermiT`: `C ⊑ E`.
#[test]
fn superread_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubDataPropertyOf(:d :e)
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(DataHasValue(:e "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:e "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "superread");
}

/// `≤1 owl:topDataProperty` over three unrelated properties. Outside OWL 2 DL (`HermiT` rejects it); by the semantics `C` is unsatisfiable. Pins the top-data-property union.
#[test]
fn top_triple_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C ObjectIntersectionOf(DataMaxCardinality(1 owl:topDataProperty) DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)) DataSomeValuesFrom(:e DataOneOf("3"^^xsd:integer "5"^^xsd:integer)) DataSomeValuesFrom(:f DataOneOf("1"^^xsd:integer "5"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (true, false), "top_triple");
}

/// `¬(≤0 d.{1,2})` (a negative `Max`, NNF `≥1 d.{1,2}`) is the only generator. `HermiT`: `C ⊑ E`.
#[test]
fn negmax_gen_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C ObjectComplementOf(DataMaxCardinality(0 :d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "negmax_gen");
}

/// the reads come through `EquivalentClasses`, which reads both polarities. `HermiT`: `C ⊑ E`.
#[test]
fn eq_read_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
EquivalentClasses(:E1 DataHasValue(:d "1"^^xsd:integer))
EquivalentClasses(:E2 DataHasValue(:d "2"^^xsd:integer))
SubClassOf(:E1 :E) SubClassOf(:E2 :E)
)"#;
    assert_eq!(flagged(src), (true, false), "eq_read");
}

/// the reads come through `DisjointClasses`, which reads negatively. `HermiT`: `G ≡ C ⊓ F` unsatisfiable.
#[test]
fn disj_read_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(DataProperty(:f)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:E1)) Declaration(Class(:E2))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
DisjointClasses(DataHasValue(:d "1"^^xsd:integer) :F)
DisjointClasses(DataHasValue(:d "2"^^xsd:integer) :F)
EquivalentClasses(:G ObjectIntersectionOf(:C :F))
)"#;
    assert_eq!(flagged(src), (true, false), "disj_read");
}

/// `¬∃d.¬{3,5}` and `¬∃d.¬{1,5}` on a left-hand side broadcast the positive keys `{3,5}` and `{1,5}` (double negation) against `∃d.{1,3}`: jointly empty. Clause (a) must read positive broadcast keys, not only `broadcast` (Fable review of D). `HermiT`: `C` unsatisfiable.
#[test]
fn notsome_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://ex.org/o>
Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G))
Declaration(DataProperty(:d)) Declaration(DataProperty(:e))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)))
SubClassOf(DataSomeValuesFrom(:d DataComplementOf(DataOneOf("3"^^xsd:integer "5"^^xsd:integer))) owl:Nothing)
SubClassOf(DataSomeValuesFrom(:d DataComplementOf(DataOneOf("1"^^xsd:integer "5"^^xsd:integer))) owl:Nothing)
)"#;
    assert_eq!(flagged(src), (true, false), "notsome");
}

/// `notsome` with the two broadcasts as `C ⊑ ¬∃d.¬K`. `HermiT`: `C` unsatisfiable.
#[test]
fn notsome2_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://ex.org/o>
Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G))
Declaration(DataProperty(:d)) Declaration(DataProperty(:e))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "3"^^xsd:integer)))
SubClassOf(:C ObjectComplementOf(DataSomeValuesFrom(:d DataComplementOf(DataOneOf("3"^^xsd:integer "5"^^xsd:integer)))))
SubClassOf(:C ObjectComplementOf(DataSomeValuesFrom(:d DataComplementOf(DataOneOf("1"^^xsd:integer "5"^^xsd:integer)))))
)"#;
    assert_eq!(flagged(src), (true, false), "notsome2");
}

/// the generator on `d`, the reads on `e`, with `EquivalentDataProperties(d, e)`: the union over equivalent properties is what joins them. Inside the certified fragment. `HermiT`: `C ⊑ E`.
#[test]
fn eqprop_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://ex.org/o>
Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G))
Declaration(DataProperty(:d)) Declaration(DataProperty(:e))
EquivalentDataProperties(:d :e)
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(DataHasValue(:e "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:e "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (true, false), "eqprop");
}

/// `rng_obj` with `{1,2}` also read on `d`, so the key is seen without the range: only walking the object-property range filler finds the generator. `HermiT`: `C ⊑ E`.
#[test]
fn rng_seen_stays_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
Declaration(ObjectProperty(:r)) ObjectPropertyRange(:r DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:C ObjectSomeValuesFrom(:r :F))
SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:d "2"^^xsd:integer) :E)
SubClassOf(ObjectSomeValuesFrom(:r :E) :E)
SubClassOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) :F)
)"#;
    assert_eq!(flagged(src), (true, false), "rng_seen");
}

// ── Fable review of #648: each pins one walk path that a clearing sabotage left uncovered. ──

/// The only generator is an `ABox` `ClassAssertion` of `∃d.{1,2}`, and the key is also seen
/// on `e`: the walk must read class assertions.
#[test]
fn a_class_assertion_generator_stays_flagged() {
    assert!(flagged_body(&format!(
        "ClassAssertion(DataSomeValuesFrom(:d {K12}) :a)\n\
         SubClassOf(DataHasValue(:d {ONE}) :E)\nSubClassOf(DataHasValue(:d {TWO}) :E)\n\
         SubClassOf(:F DataSomeValuesFrom(:e {K12}))"
    )));
}

/// `¬(≤2 d.{1,2})` is `≥3 d.{1,2}`: counting, which the counting clause must see through
/// the negation.
#[test]
fn a_negated_max_counts_and_stays_flagged() {
    assert!(flagged_body(&format!(
        "SubClassOf(:C ObjectComplementOf(DataMaxCardinality(2 :d {K12})))\n\
         SubClassOf(:F DataHasValue(:d {ONE}))"
    )));
}

/// `{1}` and `{2}` are read on `d` and on `e`, with the generator on either one (Fable's
/// canary for the role in the memo key). Which test a memo key without the role breaks
/// depends on axiom order: in the sabotage run it was `a_class_assertion_generator_stays_flagged`.
#[test]
fn reads_on_two_properties_stay_flagged_whichever_carries_the_generator() {
    for (gen_on, other) in [(":d", ":e"), (":e", ":d")] {
        assert!(
            flagged_body(&format!(
                "SubClassOf(DataHasValue({other} {ONE}) :F)\nSubClassOf(DataHasValue({other} {TWO}) :F)\n\
             SubClassOf(:C DataSomeValuesFrom({gen_on} {K12}))\n\
             SubClassOf(DataHasValue({gen_on} {ONE}) :E)\nSubClassOf(DataHasValue({gen_on} {TWO}) :E)"
            )),
            "generator on {gen_on}"
        );
    }
}

/// `DisjointUnion` members are read at both polarities (`E ≡ m₁ ⊔ m₂`), so the `hasValue`
/// members are negative reads against `∃d.{1,2}`.
#[test]
fn disjoint_union_members_are_read_negatively() {
    assert!(flagged_body(&format!(
        "DisjointUnion(:E DataHasValue(:d {ONE}) DataHasValue(:d {TWO}))\n\
         SubClassOf(:C DataSomeValuesFrom(:d {K12}))"
    )));
}

/// A three-member `EquivalentDataProperties` joins all three properties, whatever the
/// operand order (a union of the first pair only would split the generator from the reads).
#[test]
fn three_equivalent_properties_join_in_any_order() {
    for order in [":d :e :g", ":g :e :d", ":e :g :d"] {
        assert!(
            flagged_body(&format!(
                "Declaration(DataProperty(:g))\nEquivalentDataProperties({order})\n\
             SubClassOf(:C DataSomeValuesFrom(:g {K12}))\n\
             SubClassOf(DataHasValue(:d {ONE}) :E)\nSubClassOf(DataHasValue(:d {TWO}) :E)"
            )),
            "{order}"
        );
    }
}

/// A range key is a broadcast key: a pinned plain literal against `Range(d, rdf:langString)`
/// (no told edge between them, as `lg_top2`) reaches clause (b) only through it. Pins the
/// walk, not a miss.
#[test]
fn a_range_key_meets_a_pinned_literal_and_stays_flagged() {
    assert!(flagged_body(
        "DataPropertyRange(:d rdf:langString)\nSubClassOf(:C DataHasValue(:d \"a\"))"
    ));
}

// ── Un-flagged: no split can matter, and the answer matches `HermiT`. ──

/// A cover on another property (`t_otherprop`): nothing is entailed.
#[test]
fn a_cover_on_another_property_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataSomeValuesFrom(:d DatatypeRestriction(xsd:integer xsd:minInclusive "1"^^xsd:integer xsd:maxInclusive "2"^^xsd:integer)))
SubClassOf(DataHasValue(:e "1"^^xsd:integer) :E)
SubClassOf(DataHasValue(:e "2"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (false, true));
    assert!(!classify(src).is_subclass(C, E));
}

/// Two positive enumerations and no read: no node can need a split.
#[test]
fn positive_only_enumerations_are_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)))
SubClassOf(:F DataSomeValuesFrom(:d DataOneOf("2"^^xsd:integer "3"^^xsd:integer)))
)"#;
    assert_eq!(flagged(src), (false, true));
    let c = classify(src);
    assert!(!c.is_subclass(C, F) && !c.is_subclass(F, C));
}

/// A literal under a range it lies in, with the told edge: `C ⊑ E` is found and certified.
#[test]
fn a_literal_under_its_range_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:integer) SubClassOf(:C DataHasValue(:d "1"^^xsd:integer)) SubClassOf(DataHasValue(:d "1"^^xsd:integer) :E)
)"#;
    assert_eq!(flagged(src), (false, true));
    assert!(classify(src).is_subclass(C, E));
}

/// Two overlapping enumerations on two properties of one class: nothing is entailed.
#[test]
fn overlapping_enumerations_on_two_properties_are_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer)) DataSomeValuesFrom(:e DataOneOf("2"^^xsd:integer "3"^^xsd:integer))))
)"#;
    assert_eq!(flagged(src), (false, true));
    assert!(classify(src).unsatisfiable_classes().is_empty());
}

/// Ranges and asserted literals only (`ore_ont_11949`'s shape): `xsd:integer` meets
/// `xsd:long` on another property, and every literal has its told edge.
#[test]
fn ranges_and_literals_are_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
DataPropertyRange(:d xsd:integer)
DataPropertyRange(:e xsd:long)
DataPropertyAssertion(:d :a "5"^^xsd:integer)
DataPropertyAssertion(:e :b "7"^^xsd:long)
SubClassOf(:C DataHasValue(:d "5"^^xsd:integer))
)"#;
    let c = classify(src);
    assert!(!c.stats().data_case_split_risk);
    assert!(c.unsatisfiable_classes().is_empty());
}

/// A literal zero is one value since #640, so `hasValue(d, 0.0)` pins, and its told edge
/// into `double[0, 1]` decides the read: `C ⊑ E` is found and certified (`HermiT` agrees).
#[test]
fn a_literal_zero_under_a_range_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(Class(:G)) Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b))
SubClassOf(:C DataHasValue(:d "0.0"^^xsd:double))
SubClassOf(DataSomeValuesFrom(:d DatatypeRestriction(xsd:double xsd:minInclusive "0.0"^^xsd:double xsd:maxInclusive "1.0"^^xsd:double)) :E)
)"#;
    assert_eq!(flagged(src), (false, true));
    assert!(classify(src).is_subclass(C, E));
}

/// A literal past `i64` under the range `nonNegativeInteger`: since #641 the literal has a
/// told edge into the range, so its membership is decided. `HermiT`: consistent.
#[test]
fn a_whole_decimal_past_i64_under_its_range_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:nonNegativeInteger)
DataPropertyAssertion(:d :a "100000000000000000000.0"^^xsd:decimal)
)"#;
    assert!(!classify(src).stats().data_case_split_risk);
    assert!(consistent(src));
}

/// The same literal under a complemented range: the told edge makes it clash with the
/// range, and rustdl finds the inconsistency since #641. `HermiT`: inconsistent.
#[test]
fn a_whole_decimal_past_i64_under_a_complemented_range_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataComplementOf(xsd:nonNegativeInteger))
DataPropertyAssertion(:d :a "100000000000000000000.0"^^xsd:decimal)
)"#;
    assert!(!classify(src).stats().data_case_split_risk);
    assert!(!consistent(src));
}

/// A plain literal against a read of `rdf:PlainLiteral`: the told edge decides it, and
/// `C ⊑ E` is found and certified (`HermiT` agrees).
#[test]
fn a_plain_literal_under_plain_literal_is_not_flagged() {
    let src = r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdf:=<http://www.w3.org/1999/02/22-rdf-syntax-ns#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
SubClassOf(:C DataHasValue(:d "a"))
SubClassOf(DataSomeValuesFrom(:d rdf:PlainLiteral) :E)
)"#;
    assert_eq!(flagged(src), (false, true));
    assert!(classify(src).is_subclass(C, E));
}

// ── #645: counting and disjoint-property shapes stay uncertified. ──

/// Each #645 shape alone, and next to a cover on another property that D un-flags
/// (`HermiT`: `C` unsatisfiable in each). The two counts are decided since the #645
/// capacity fold (conversion folds `≥3 d` over a two-value range to `⊥`), so `C` must be
/// unsat in classify, certified or not. The shared disjoint value (`disj2`) is decided by
/// the tableau and stays uncertified: disjoint data properties leave the pure-EL
/// fragment, so this guards against a gate change certifying it, not against D;
/// `cnt_enum_stays_flagged` pins D's counting clause.
#[test]
fn issue_645_shapes_stay_uncertified() {
    let other = "SubClassOf(:F DataSomeValuesFrom(:e DatatypeRestriction(xsd:integer \
                 xsd:minInclusive \"1\"^^xsd:integer xsd:maxInclusive \"2\"^^xsd:integer)))\n\
                 SubClassOf(DataHasValue(:d \"1\"^^xsd:integer) :G)";
    for (what, s) in [
        (
            "cnt_bool_unq",
            r"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d xsd:boolean)
SubClassOf(:C DataMinCardinality(3 :d))
)",
        ),
        (
            "cnt_range_unq",
            r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DataPropertyRange(:d DataOneOf("1"^^xsd:integer "2"^^xsd:integer))
SubClassOf(:C DataMinCardinality(3 :d))
)"#,
        ),
        (
            "disj2",
            r#"Prefix(:=<http://ex.org/t#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://ex.org/t>
Declaration(DataProperty(:d)) Declaration(DataProperty(:e)) Declaration(Class(:C)) Declaration(Class(:E)) Declaration(Class(:F)) Declaration(NamedIndividual(:a))
DisjointDataProperties(:d :e)
SubClassOf(:C ObjectIntersectionOf(DataHasValue(:d "1"^^xsd:integer) DataHasValue(:e "1"^^xsd:integer)))
)"#,
        ),
    ] {
        let with_other = format!(
            "{}\nDeclaration(Class(:G))\n{other}\n)",
            s.trim_end().strip_suffix(')').unwrap()
        );
        for (form, src) in [("alone", s.to_string()), ("+ a cover", with_other)] {
            let c = classify(&src);
            if what.starts_with("cnt_") {
                assert!(
                    c.is_subclass(C, NOTHING),
                    "{what} {form}: C unsat (the fold)"
                );
            } else {
                assert!(!c.completeness_guaranteed(), "{what} {form}: not certified");
            }
        }
    }
}
