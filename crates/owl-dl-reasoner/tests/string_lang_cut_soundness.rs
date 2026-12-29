//! #728 review F1: a relation cut by `RUSTDL_STRING_LANG_WORK` answers on the sound side,
//! end to end. Each ontology is classified at the default budget, where its answers are
//! `HermiT`'s, and again under budgets that cut from everything to nothing. A cut may
//! lose an unsat class or a subsumption between named classes; it may never add one.
//! `c22` is not exact at the default budget either (its unsat classes need counting
//! literals against a language under `≤ 1`, a case split, #589; rustdl signals
//! `data_case_split_risk` there), so its default answers are checked as a subset of
//! `HermiT`'s; the others must equal them.
//! Answering a cut relation as "related" (a subset, or disjoint) makes these report a
//! false unsat or subsumption at a small budget (about 2,000 work units).
//!
//! The ontologies are Fable's review canaries `c02`, `c20` and `c22`, with their `HermiT`
//! answers (`~/rustdl/sweeps/assurance/722/pr2a/fable`), and `no_count`, where a cut loses an
//! answer that nothing else finds.
// The budget is set through the environment; this file has one test, so nothing races.
#![allow(unsafe_code)]
use std::collections::BTreeSet;
use std::io::Cursor;
use std::time::Duration;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::string_lang::STRING_LANG_DROP_KIND;

const NS: &str = "http://example.org/";

struct Case {
    name: &'static str,
    src: &'static str,
    classes: &'static [&'static str],
    unsat: &'static [&'static str],
    subs: &'static [(&'static str, &'static str)],
    /// Whether rustdl's default answers equal `HermiT`'s (else: a subset of them).
    exact: bool,
}

type Answers = (BTreeSet<String>, BTreeSet<(String, String)>);

/// The unsat classes and the subsumptions between satisfiable named classes.
fn answers(case: &Case, work: Option<u64>) -> (Answers, bool) {
    // SAFETY: the only test in this binary.
    match work {
        Some(w) => unsafe { std::env::set_var("RUSTDL_STRING_LANG_WORK", w.to_string()) },
        None => unsafe { std::env::remove_var("RUSTDL_STRING_LANG_WORK") },
    }
    let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
        &mut Cursor::new(case.src.to_string()),
        ParserConfiguration::default(),
    )
    .expect("parse ofn");
    let cut = owl_dl_core::convert_ontology(&onto)
        .expect("convert")
        .dropped
        .by_kind()
        .contains_key(STRING_LANG_DROP_KIND);
    let c = owl_dl_reasoner::classify_top_down_with_timeout(&onto, Duration::from_secs(30))
        .expect("classify");
    unsafe { std::env::remove_var("RUSTDL_STRING_LANG_WORK") };
    let unsat: BTreeSet<String> = c
        .unsatisfiable_classes()
        .iter()
        .filter_map(|s| s.strip_prefix(NS).map(str::to_string))
        .collect();
    let mut subs = BTreeSet::new();
    for a in case.classes {
        for b in case.classes {
            if a != b
                && !unsat.contains(*a)
                && c.is_subclass(&format!("{NS}{a}"), &format!("{NS}{b}"))
            {
                subs.insert(((*a).to_string(), (*b).to_string()));
            }
        }
    }
    ((unsat, subs), cut)
}

#[test]
fn a_cut_never_adds_an_answer() {
    let mut cut_somewhere = false;
    let mut lost_somewhere = false;
    for case in CASES {
        let (full, full_cut) = answers(case, None);
        assert!(
            !full_cut,
            "{}: nothing is cut at the default budget",
            case.name
        );
        let unsat: BTreeSet<String> = case.unsat.iter().map(|s| (*s).to_string()).collect();
        let subs: BTreeSet<(String, String)> = case
            .subs
            .iter()
            .map(|(a, b)| ((*a).to_string(), (*b).to_string()))
            .collect();
        if case.exact {
            assert_eq!(full, (unsat, subs), "{}: HermiT's answers", case.name);
        } else {
            assert!(
                full.0.is_subset(&unsat) && full.1.is_subset(&subs),
                "{}: within HermiT's answers: {full:?}",
                case.name
            );
        }
        for work in [0, 100, 500, 1000, 2000, 4000, 8000, 32_000, 128_000] {
            let ((u, s), cut) = answers(case, Some(work));
            let extra_u: Vec<&String> = u.difference(&full.0).collect();
            // A class unsat at the full budget is below every class, so a cut that
            // loses its unsat proof may still derive its subsumptions: entailed, not extra.
            let extra_s: Vec<&(String, String)> = s
                .difference(&full.1)
                .filter(|(a, _)| !full.0.contains(a))
                .collect();
            assert!(
                extra_u.is_empty() && extra_s.is_empty(),
                "{} at work {work}: a cut added unsat {extra_u:?}, subsumptions {extra_s:?}",
                case.name
            );
            cut_somewhere |= cut;
            lost_somewhere |= u.len() < full.0.len() || s.len() < full.1.len();
        }
    }
    // The instrument: the budgets do cut, and a cut does lose answers here.
    assert!(cut_somewhere, "no budget cut anything");
    assert!(lost_somewhere, "no cut lost an answer");
}

const CASES: &[Case] = &[
    Case {
        name: "c02_len_spellings",
        src: r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://example.org/c02_len_spellings>
Declaration(DataProperty(:p))
Declaration(DataProperty(:q))
Declaration(NamedIndividual(:i))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
EquivalentClasses(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*" xsd:minLength "2"^^xsd:nonNegativeInteger xsd:maxLength "70"^^xsd:nonNegativeInteger)))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]{2,70}")))
SubClassOf(:C ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*" xsd:minLength "2"^^xsd:nonNegativeInteger xsd:maxLength "70"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]{2,70}"))))
SubClassOf(:D ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*" xsd:minLength "2"^^xsd:nonNegativeInteger xsd:maxLength "70"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "[ab]{2,70}")))))
)
"#,
        classes: &["A", "B", "C", "D"],
        unsat: &["D"],
        subs: &[("A", "B"), ("B", "A"), ("C", "A"), ("C", "B")],
        exact: true,
    },
    Case {
        name: "c20_maxlen",
        src: r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://example.org/c20_maxlen>
Declaration(DataProperty(:p))
Declaration(DataProperty(:q))
Declaration(NamedIndividual(:i))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
Declaration(Class(:E))
EquivalentClasses(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a*" xsd:maxLength "70"^^xsd:nonNegativeInteger)))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a{0,70}")))
EquivalentClasses(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a{0,69}")))
SubClassOf(:D ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a*" xsd:maxLength "70"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "a{0,70}")))))
SubClassOf(:E ObjectIntersectionOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a*" xsd:maxLength "70"^^xsd:nonNegativeInteger)) DataAllValuesFrom(:p DataComplementOf(DatatypeRestriction(xsd:string xsd:pattern "a{0,69}")))))
)
"#,
        classes: &["A", "B", "C", "D", "E"],
        unsat: &["D"],
        subs: &[
            ("A", "B"),
            ("B", "A"),
            ("C", "A"),
            ("C", "B"),
            ("E", "A"),
            ("E", "B"),
        ],
        exact: true,
    },
    Case {
        name: "c22_max_card",
        src: r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Prefix(rdfs:=<http://www.w3.org/2000/01/rdf-schema#>)
Ontology(<http://example.org/c22_max_card>
Declaration(DataProperty(:p))
Declaration(DataProperty(:q))
Declaration(NamedIndividual(:i))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
Declaration(Class(:D))
SubClassOf(:A ObjectIntersectionOf(DataMaxCardinality(1 :p DatatypeRestriction(xsd:string xsd:pattern "[a-c]+")) DataHasValue(:p "a") DataHasValue(:p "b")))
SubClassOf(:B ObjectIntersectionOf(DataMaxCardinality(1 :p DatatypeRestriction(xsd:string xsd:pattern "[a-c]+")) DataHasValue(:p "a") DataHasValue(:p "x")))
SubClassOf(:C ObjectIntersectionOf(DataMaxCardinality(1 :p DatatypeRestriction(xsd:string xsd:pattern "[a-c]+")) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a+")) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "aa*"))))
SubClassOf(:D ObjectIntersectionOf(DataMaxCardinality(1 :p DatatypeRestriction(xsd:string xsd:pattern "[a-c]+")) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "a+")) DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "b+"))))
)
"#,
        classes: &["A", "B", "C", "D"],
        unsat: &["A", "D"],
        subs: &[],
        exact: false,
    },
    // No class counts data values here. In the other cases some do, and `classify` then
    // decides them on the main tableau, which finds the answers a cut hides.
    Case {
        name: "no_count",
        src: r#"Prefix(:=<http://example.org/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Prefix(owl:=<http://www.w3.org/2002/07/owl#>)
Ontology(<http://example.org/no_count>
Declaration(DataProperty(:p))
Declaration(Class(:A))
Declaration(Class(:B))
Declaration(Class(:C))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]*" xsd:minLength "2"^^xsd:nonNegativeInteger xsd:maxLength "30"^^xsd:nonNegativeInteger)))
SubClassOf(DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]{2,30}")) :B)
SubClassOf(:C DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[ab]{2,31}")))
)
"#,
        classes: &["A", "B", "C"],
        unsat: &[],
        subs: &[("A", "B")],
        exact: true,
    },
];
