//! #722 (stage 2a) review condition 1: a conversion's answer never depends on the
//! process-wide memo of compiled string languages. The memo can only change speed. That holds also
//! where the per-conversion relation budget cuts, which must land at the same point
//! whatever the memo holds.
// The budget is set through the environment, under `ENV`.
#![allow(unsafe_code)]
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

/// Ten pairwise-related language keys: plenty of inclusion and disjointness work.
fn many_keys() -> SetOntology<RcStr> {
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
    onto(&body)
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
