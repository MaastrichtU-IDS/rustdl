//! #722 (stage 2a) review condition 1: a conversion's answer never depends on the
//! process-wide memo of compiled string languages. The memo can only change speed. That holds also
//! where the per-conversion relation budget cuts, which must land at the same point
//! whatever the memo holds.
// The budget is set through the environment, under `ENV`.
#![allow(unsafe_code)]
use std::collections::BTreeSet;
use std::fmt::Write as _;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::string_lang::{STRING_LANG_DROP_KIND, clear_memo};

/// The budget is read from the environment, which is process-wide.
static ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Ontology(<http://e/o>\nDeclaration(DataProperty(:p))\n{body}\n)\n"
    );
    read_ofn(
        &mut std::io::Cursor::new(src),
        ParserConfiguration::default(),
    )
    .expect("parse")
    .0
}

/// Everything a conversion decides: axioms, the class vocabulary, the dropped tally.
fn fingerprint(o: &SetOntology<RcStr>) -> String {
    let out = owl_dl_core::convert_ontology(o).expect("convert");
    let mut axioms: Vec<String> = out.axioms.iter().map(|a| format!("{a:?}")).collect();
    axioms.sort();
    let n = u32::try_from(out.vocabulary.num_classes()).expect("fits");
    let classes: Vec<&str> = (0..n)
        .map(|i| out.vocabulary.class_iri(owl_dl_core::ClassId::new(i)))
        .collect();
    format!("{axioms:?}\n{classes:?}\n{:?}", out.dropped.by_kind())
}

/// The relations conversion seeded between string keys, by class IRI: every
/// `SubClassOf` and `DisjointClasses` whose operands are (negated) named classes, one of
/// them a string `DKey`. Ids are per conversion, so they are resolved to IRIs.
fn seeded_relations(o: &SetOntology<RcStr>) -> BTreeSet<String> {
    use owl_dl_core::{Axiom, ConceptExpr, ConceptId};
    let out = owl_dl_core::convert_ontology(o).expect("convert");
    let name = |c: ConceptId| -> Option<String> {
        match out.concepts.get(c) {
            ConceptExpr::Atomic(k) => Some(out.vocabulary.class_iri(*k).to_string()),
            ConceptExpr::Not(x) => match out.concepts.get(*x) {
                ConceptExpr::Atomic(k) => Some(format!("¬{}", out.vocabulary.class_iri(*k))),
                _ => None,
            },
            _ => None,
        }
    };
    let mut rels = BTreeSet::new();
    for a in &out.axioms {
        let row = match a {
            Axiom::SubClassOf { sub, sup } => name(*sub)
                .zip(name(*sup))
                .map(|(x, y)| format!("{x} ⊑ {y}")),
            Axiom::DisjointClasses(cs) => cs
                .iter()
                .map(|&c| name(c))
                .collect::<Option<Vec<_>>>()
                .map(|v| format!("disjoint {v:?}")),
            _ => None,
        };
        if let Some(r) = row.filter(|r| r.contains("rustdl-dkey:str")) {
            rels.insert(r);
        }
    }
    rels
}

/// `seeded_relations` under `RUSTDL_STRING_LANG_WORK=work`, with the memo cleared.
fn relations_at(o: &SetOntology<RcStr>, work: Option<u64>) -> BTreeSet<String> {
    // SAFETY: tests touching the environment hold `ENV`.
    if let Some(w) = work {
        unsafe { std::env::set_var("RUSTDL_STRING_LANG_WORK", w.to_string()) };
    }
    clear_memo();
    let r = seeded_relations(o);
    unsafe { std::env::remove_var("RUSTDL_STRING_LANG_WORK") };
    r
}

/// Ten pairwise-related language keys: plenty of inclusion and disjointness work.
fn many_keys() -> SetOntology<RcStr> {
    onto(&many_keys_body())
}

fn many_keys_body() -> String {
    let pats = [
        "[a-z]+",
        "[a-z]+[0-9]",
        "[a-z0-9]+",
        "[0-9]+",
        "[a-f]*q",
        "x[a-z]*",
        "[a-c]+[0-9]{2}",
        "(ab)+",
        "a[a-z]*",
        "[0-9a-f]{3,}",
    ];
    let mut body = String::new();
    for (i, p) in pats.iter().enumerate() {
        let _ = writeln!(
            body,
            "Declaration(Class(:C{i}))\nEquivalentClasses(:C{i} DataSomeValuesFrom(:p \
             DatatypeRestriction(xsd:string xsd:pattern \"{p}\")))"
        );
    }
    body
}

fn other_keys() -> SetOntology<RcStr> {
    onto(
        "Declaration(Class(:D))\nSubClassOf(:D DataSomeValuesFrom(:p DatatypeRestriction(\
         xsd:string xsd:pattern \"[a-z]+[0-9]\")))\nSubClassOf(:D DataAllValuesFrom(:p \
         DatatypeRestriction(xsd:string xsd:pattern \"(ab)+\")))",
    )
}

fn check_memo_independent(o: &SetOntology<RcStr>) -> String {
    clear_memo();
    let cold = fingerprint(o);
    let warm = fingerprint(o);
    assert_eq!(cold, warm, "a warm memo changed the conversion");
    clear_memo();
    let _ = fingerprint(&other_keys());
    let primed = fingerprint(o);
    assert_eq!(
        cold, primed,
        "a memo primed by another ontology changed the conversion"
    );
    cold
}

#[test]
fn the_memo_changes_nothing() {
    let _g = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let fp = check_memo_independent(&many_keys());
    assert!(
        fp.contains("str:~"),
        "the instrument: language keys were minted"
    );
    assert!(
        !fp.contains(STRING_LANG_DROP_KIND),
        "nothing cut at the default budget"
    );
}

/// `fingerprint` under `RUSTDL_STRING_LANG_WORK=work`, with the memo cleared.
fn at_work(o: &SetOntology<RcStr>, work: u64) -> String {
    // SAFETY: tests touching the environment hold `ENV`.
    unsafe { std::env::set_var("RUSTDL_STRING_LANG_WORK", work.to_string()) };
    clear_memo();
    let fp = fingerprint(o);
    unsafe { std::env::remove_var("RUSTDL_STRING_LANG_WORK") };
    fp
}

#[test]
fn a_budget_cut_is_deterministic_and_recorded() {
    let _g = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let o = many_keys();
    clear_memo();
    let full = fingerprint(&o);
    let none = at_work(&o, 0);
    // A budget that cuts part way: something decided, something not. A budget that cuts
    // everything (or nothing) cannot tell where the cut lands.
    let work = (8..=24)
        .map(|e| 1u64 << e)
        .find(|&w| {
            let fp = at_work(&o, w);
            fp != full && fp != none
        })
        .expect("a budget that cuts part way");
    // SAFETY: as above.
    unsafe { std::env::set_var("RUSTDL_STRING_LANG_WORK", work.to_string()) };
    let cut = check_memo_independent(&o);
    let again = check_memo_independent(&o);
    unsafe { std::env::remove_var("RUSTDL_STRING_LANG_WORK") };
    assert_eq!(cut, again, "the cut lands at the same point");
    assert_ne!(cut, none, "the cut is part way, as found: not everything");
    assert_ne!(cut, full, "the cut is part way, as found: not nothing");
    assert!(
        cut.contains(STRING_LANG_DROP_KIND),
        "a cut is recorded: {cut}"
    );
    assert!(none.contains(STRING_LANG_DROP_KIND));
    assert!(!full.contains(STRING_LANG_DROP_KIND));
}

/// #728 review F1: a cut answers on the sound side. Every relation seeded under a cutting
/// budget is one the full budget seeds too: a cut may lose a subset or a disjointness,
/// never add one. Checked at every budget from nothing to enough.
#[test]
fn a_budget_cut_only_loses_relations() {
    let _g = ENV
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Functional, so two fillers of `p` must meet: disjointness is seeded too.
    let o = onto(&format!("{}FunctionalDataProperty(:p)", many_keys_body()));
    let full = relations_at(&o, None);
    // The instrument: the full budget seeds both kinds of relation.
    assert!(
        full.iter().any(|r| r.contains(" ⊑ ") && !r.contains('¬')),
        "{full:#?}"
    );
    assert!(
        full.iter()
            .any(|r| r.starts_with("disjoint") || r.contains('¬')),
        "{full:#?}"
    );
    let mut lost_some = false;
    for work in std::iter::once(0).chain((6..=24).map(|e| 1u64 << e)) {
        let cut = relations_at(&o, Some(work));
        let extra: Vec<&String> = cut.difference(&full).collect();
        assert!(extra.is_empty(), "work {work}: a cut added {extra:#?}");
        lost_some |= cut.len() < full.len();
    }
    assert!(lost_some, "the instrument: some budget cuts a relation");
}
