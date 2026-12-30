//! #722 stage 3b: string-language keys counted by the tableau's datatype check.
//!
//! Every verdict here was adjudicated by `HermiT` (the canary files and outputs are kept
//! under the stage's sweep records), and by hand where the comment derives it. Negatives
//! come first: each must stay satisfiable or consistent, and a wrong answer there is a
//! false positive.
//!
//! The finite-language canaries (`P1`, `P2`) have `DataOneOf` twins of 676 and 702
//! literals. The tests that set `RUSTDL_STRING_CHECK_WORK` or `RUSTDL_STRING_LANG_COUNT`
//! hold [`ENV`], and so does every other test, so no test reads a value another set.
use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use std::io::Cursor;
use std::sync::{Mutex, MutexGuard, PoisonError};

static ENV: Mutex<()> = Mutex::new(());

fn lock() -> MutexGuard<'static, ()> {
    ENV.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Sets `key` to `val` while held (`ENV` must be held), restoring the prior value.
struct Var(&'static str, Option<std::ffi::OsString>);
impl Var {
    #[allow(unsafe_code)]
    fn set(key: &'static str, val: &str) -> Self {
        let prior = std::env::var_os(key);
        // SAFETY: every test of this binary holds `ENV`.
        unsafe { std::env::set_var(key, val) };
        Self(key, prior)
    }
}
impl Drop for Var {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: as in `set`.
        unsafe {
            match self.1.take() {
                Some(v) => std::env::set_var(self.0, v),
                None => std::env::remove_var(self.0),
            }
        }
    }
}

fn parse(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://e/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
         Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://e/o>\nDeclaration(Class(:A)) Declaration(Class(:C)) \
         Declaration(Class(:D))\nDeclaration(DataProperty(:p)) Declaration(DataProperty(:q)) \
         Declaration(ObjectProperty(:r))\nDeclaration(NamedIndividual(:x))\n{body}\n)\n"
    );
    read_ofn(&mut Cursor::new(src), ParserConfiguration::default())
        .expect("parse ofn")
        .0
}

fn pat(p: &str) -> String {
    format!(r#"DatatypeRestriction(xsd:string xsd:pattern "{p}")"#)
}

fn one_of(words: &[String]) -> String {
    let w: Vec<String> = words.iter().map(|w| format!("\"{w}\"")).collect();
    format!("DataOneOf({})", w.join(" "))
}

fn and(parts: &[String]) -> String {
    format!("ObjectIntersectionOf({})", parts.join(" "))
}

const FUNCTIONAL: &str = "FunctionalDataProperty(:p)";
const SUB_Q_P: &str = "SubDataPropertyOf(:q :p)";

/// The answers for `:A` in `extra` + `A ⊑ shape`, per surface.
#[derive(Debug)]
#[allow(clippy::struct_excessive_bools)]
struct Answers {
    /// `is_class_satisfiable`.
    sat: bool,
    /// `classify` (top-down) and `classify_n2`: whether `:A` is unsatisfiable.
    unsat_top_down: bool,
    unsat_n2: bool,
    /// `completeness_guaranteed` of the top-down run.
    guaranteed: bool,
    string_check_incomplete: u64,
}

fn answers(extra: &[&str], shape: &str) -> Answers {
    let onto = parse(&format!("{}\nSubClassOf(:A {shape})", extra.join("\n")));
    let a = "http://e/A";
    let sat = owl_dl_reasoner::is_class_satisfiable(&onto, a).expect("sat");
    let d = std::time::Duration::from_secs(30);
    let td = owl_dl_reasoner::classify_top_down_with_timeout(&onto, d).expect("classify");
    let n2 = owl_dl_reasoner::classify_n2_with_timeout(&onto, d).expect("classify n2");
    let has = |c: &owl_dl_reasoner::Classification| c.unsatisfiable_classes().contains(&a);
    Answers {
        sat,
        unsat_top_down: has(&td),
        unsat_n2: has(&n2),
        guaranteed: td.completeness_guaranteed(),
        string_check_incomplete: td.stats().string_check_incomplete,
    }
}

/// A negative: `:A` is satisfiable on every surface.
fn assert_sat(id: &str, extra: &[&str], shape: &str) {
    let r = answers(extra, shape);
    assert!(
        r.sat && !r.unsat_top_down && !r.unsat_n2,
        "{id}: a false unsat: {r:?}"
    );
}

/// A positive decided on every surface.
fn assert_unsat(id: &str, extra: &[&str], shape: &str) {
    let r = answers(extra, shape);
    assert!(
        !r.sat && r.unsat_top_down && r.unsat_n2,
        "{id}: a missed unsat: {r:?}"
    );
}

/// A positive the single query decides, which classify may miss only on the saturation
/// fast path, signalled by `completeness_guaranteed: false` (#589: the EL saturator has
/// no per-node conjunction check, by design of this stage).
fn assert_unsat_query_classify_signalled(id: &str, extra: &[&str], shape: &str) {
    let r = answers(extra, shape);
    assert!(!r.sat, "{id}: the query misses it: {r:?}");
    assert!(
        (r.unsat_top_down && r.unsat_n2) || !r.guaranteed,
        "{id}: classify misses it unsignalled: {r:?}"
    );
}

fn two_letters() -> Vec<String> {
    let az = || (b'a'..=b'z').map(char::from);
    az().flat_map(|a| az().map(move |b| format!("{a}{b}")))
        .collect()
}

// ─── negatives ────────────────────────────────────────────────────────────────────

/// N1 (B1): "ab" and "cd" are not in `[x-z][a-z]*`, so the limit counts neither.
#[test]
fn n1_a_limit_counts_only_its_own_language() {
    let _l = lock();
    let shape = and(&[
        format!("DataAllValuesFrom(:p {})", pat("[a-z]+")),
        format!(
            "DataMinCardinality(2 :p {})",
            one_of(&["ab".into(), "cd".into()])
        ),
        format!("DataMaxCardinality(1 :p {})", pat("[x-z][a-z]*")),
    ]);
    assert_sat("N1", &[], &shape);
    let _w = Var::set("RUSTDL_STRING_CHECK_WORK", "1");
    assert_sat("N1 (work 1)", &[], &shape);
}

/// N2 (B2): "az" serves both demands under one limit, and one functional value.
#[test]
fn n2_one_value_serves_two_overlapping_demands() {
    let _l = lock();
    assert_sat(
        "N2",
        &[],
        &and(&[
            format!("DataMinCardinality(1 :p {})", pat("a[a-z]*")),
            format!("DataMinCardinality(1 :p {})", pat("[a-z]*z")),
            format!("DataMaxCardinality(1 :p {})", pat("[a-z]+")),
        ]),
    );
    assert_sat(
        "N2f",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]*z")),
        ]),
    );
}

/// N3: `[a-z]{2}` holds exactly 676 strings (the off-by-one family of P1).
#[test]
fn n3_exactly_676_two_letter_strings() {
    let _l = lock();
    let l = pat("[a-z]{2}");
    assert_sat("N3a", &[], &format!("DataMinCardinality(676 :p {l})"));
    assert_sat(
        "N3b",
        &[],
        &and(&[
            format!("DataMinCardinality(676 :p {l})"),
            format!("DataMaxCardinality(676 :p {l})"),
        ]),
    );
}

/// N4: the three keys meet at "az", so one functional value carries all three.
#[test]
fn n4_a_triple_that_meets() {
    let _l = lock();
    assert_sat(
        "N4",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]*z")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]{2}")),
        ]),
    );
}

/// N5: "ab" is in `a[a-z]*` and not in `[a-z]*z` (a complement that leaves a value), as a
/// `∀` complement on the same node as the demand.
#[test]
fn n5_a_complement_that_leaves_a_value() {
    let _l = lock();
    assert_sat(
        "N5",
        &[],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataAllValuesFrom(:p DataComplementOf({}))", pat("[a-z]*z")),
        ]),
    );
}

/// N6: two specs, one language: key inequality is never language inequality.
#[test]
fn n6_two_spellings_of_one_language() {
    let _l = lock();
    assert_sat(
        "N6",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]{2}")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z][a-z]")),
        ]),
    );
}

/// N7: under `≤1 p`, a pair whose relation the budget cuts is never disjoint.
#[test]
fn n7_a_cut_pair_is_never_disjoint() {
    let _l = lock();
    let shape = and(&[
        "DataMaxCardinality(1 :p)".to_string(),
        format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
        format!("DataSomeValuesFrom(:p {})", pat("[a-z]*z")),
    ]);
    assert_sat("N7", &[], &shape);
    let _w = Var::set("RUSTDL_STRING_CHECK_WORK", "1");
    assert_sat("N7 (work 1)", &[], &shape);
}

/// N8 (the plan's correction of design §7): the qualified `=2` counts only values in
/// `a|b`, so `{a, b, c}` is a model.
#[test]
fn n8_a_qualified_exact_leaves_other_values() {
    let _l = lock();
    assert_sat(
        "N8",
        &[],
        &and(&[
            format!("DataExactCardinality(2 :p {})", pat("a|b")),
            r#"DataHasValue(:p "c")"#.to_string(),
        ]),
    );
}

/// N9: the boundary of the unqualified limit.
#[test]
fn n9_two_values_under_an_unqualified_two() {
    let _l = lock();
    assert_sat(
        "N9",
        &[],
        &and(&[
            "DataMaxCardinality(2 :p)".to_string(),
            format!("DataMinCardinality(2 :p {})", pat("[a-z]+")),
        ]),
    );
}

/// N10: a limit on a sub-role does not bound its super-role.
#[test]
fn n10_a_sub_role_limit_is_not_lifted() {
    let _l = lock();
    assert_sat(
        "N10",
        &[SUB_Q_P],
        &and(&[
            "DataMaxCardinality(1 :q)".to_string(),
            format!("DataMinCardinality(2 :p {})", pat("[a-z]+")),
        ]),
    );
}

// ─── positives ────────────────────────────────────────────────────────────────────

/// P1: 677 values in a 676-word language; the `DataOneOf` twin agrees (Konclude ∩ `HermiT`).
#[test]
fn p1_more_values_than_a_finite_language_holds() {
    let _l = lock();
    assert_unsat(
        "P1",
        &[],
        &format!("DataMinCardinality(677 :p {})", pat("[a-z]{2}")),
    );
    assert_unsat(
        "P1d",
        &[],
        &format!("DataMinCardinality(677 :p {})", one_of(&two_letters())),
    );
}

/// P2: every value in `[a-z]{1,2}` (702 words), and 703 of them. Classify cuts it at its
/// default pair budget (`incomplete`), so the single query is the surface pinned here.
#[test]
fn p2_an_unqualified_demand_over_a_finite_filter() {
    let _l = lock();
    let onto = parse(&format!(
        "SubClassOf(:A {})",
        and(&[
            format!("DataAllValuesFrom(:p {})", pat("[a-z]{1,2}")),
            "DataMinCardinality(703 :p)".to_string(),
        ])
    ));
    assert!(!owl_dl_reasoner::is_class_satisfiable(&onto, "http://e/A").expect("sat"));
}

/// P3: nested under `∃r`, two values of a functional property (the g7 shape).
#[test]
fn p3_nested_demand_on_a_functional_property() {
    let _l = lock();
    assert_unsat(
        "P3",
        &[FUNCTIONAL],
        &format!(
            "ObjectSomeValuesFrom(:r DataMinCardinality(2 :p {}))",
            pat("[a-z]+")
        ),
    );
}

/// P4 (per-node, all languages): the pairwise meets are "az", "a", "z"; no word starts
/// with a, ends with z and is either one letter or starts in [b-z] and ends in [a-y]:
/// "a" does not end with z, "z" does not start with a. So the merged value is empty.
/// P4s: the third key `[a-z]{0,1}` (27 words, a finite set). P4d: f4, sets only.
#[test]
fn p4_a_triple_with_empty_meet_on_one_functional_value() {
    let _l = lock();
    let demands = |third: String| {
        and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]*z")),
            format!("DataSomeValuesFrom(:p {third})"),
        ])
    };
    assert_unsat_query_classify_signalled(
        "P4",
        &[FUNCTIONAL],
        &demands(pat("[b-z][a-z]*[a-y]|[a-z]")),
    );
    assert_unsat_query_classify_signalled("P4s", &[FUNCTIONAL], &demands(pat("[a-z]{0,1}")));
    let ab = |a: &str, b: &str| one_of(&[a.to_string(), b.to_string()]);
    assert_unsat_query_classify_signalled(
        "P4d",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", ab("a", "b")),
            format!("DataSomeValuesFrom(:p {})", ab("b", "c")),
            format!("DataSomeValuesFrom(:p {})", ab("a", "c")),
        ]),
    );
}

/// P5a: two values of a functional property. P5b: the corrected design positive.
#[test]
fn p5_exact_counts() {
    let _l = lock();
    assert_unsat(
        "P5a",
        &[FUNCTIONAL],
        &format!("DataExactCardinality(2 :p {})", pat("[a-z]+")),
    );
    assert_unsat(
        "P5b",
        &[],
        &and(&[
            "DataExactCardinality(2 :p xsd:string)".to_string(),
            format!("DataMinCardinality(2 :p {})", pat("a|b")),
            r#"DataHasValue(:p "c")"#.to_string(),
        ]),
    );
}

/// P6: disjoint languages on one functional value (stage 2a's seeded disjointness).
#[test]
fn p6_disjoint_languages_on_one_value() {
    let _l = lock();
    assert_unsat(
        "P6",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a+")),
            format!("DataSomeValuesFrom(:p {})", pat("b+")),
        ]),
    );
}

/// P7 (rule c): two values of `[a-c]{1,3}x ⊆ [a-z]+` under `≤1 p.[a-z]+`.
/// P8 (rule d): two disjoint demands inside one `≤1` limit.
#[test]
fn p7_p8_subset_and_packing() {
    let _l = lock();
    assert_unsat(
        "P7",
        &[],
        &and(&[
            format!("DataAllValuesFrom(:p {})", pat("[a-z]+")),
            format!("DataMinCardinality(2 :p {})", pat("[a-c]{1,3}x")),
            format!("DataMaxCardinality(1 :p {})", pat("[a-z]+")),
        ]),
    );
    assert_unsat(
        "P8",
        &[],
        &and(&[
            format!("DataMaxCardinality(1 :p {})", pat("[a-z]+")),
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p {})", pat("b[a-z]*")),
        ]),
    );
}

/// P9: a sub-role's two values count against the super-role's unqualified `≤1`.
#[test]
fn p9_a_sub_role_demand_under_a_super_role_limit() {
    let _l = lock();
    assert_unsat(
        "P9",
        &[SUB_Q_P],
        &and(&[
            "DataMaxCardinality(1 :p)".to_string(),
            format!("DataMinCardinality(2 :q {})", pat("[a-z]+")),
        ]),
    );
}

/// P11/P12 (per-node negation): a value in `a[a-z]*` outside `[a-z]+` (a `∀` complement),
/// and a functional value in `a[a-z]*` and in the complement of `[a-z]*`.
#[test]
fn p11_p12_a_complement_that_leaves_nothing() {
    let _l = lock();
    assert_unsat(
        "P11",
        &[],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataAllValuesFrom(:p DataComplementOf({}))", pat("[a-z]+")),
        ]),
    );
    assert_unsat(
        "P12",
        &[FUNCTIONAL],
        &and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p DataComplementOf({}))", pat("[a-z]*")),
        ]),
    );
}

// ─── residuals: sound misses that must be signalled ──────────────────────────────

/// E1: the EL multi-range shape (two ranges and a demand, pairwise meeting, triple
/// empty) is decided by no EL engine; `HermiT`: unsat. It must not read as guaranteed.
/// R2: `≥2 p.{a,b} ⊓ ≥2 p.{b,c} ⊓ ≤2 p` needs the region integer program (none, by B2).
#[test]
fn e1_r2_misses_are_signalled() {
    let _l = lock();
    let r = answers(
        &[
            &format!("DataPropertyRange(:p {})", pat("a[a-z]*")),
            &format!("DataPropertyRange(:p {})", pat("[a-z]*z")),
        ],
        &format!("DataSomeValuesFrom(:p {})", pat("[b-z][a-z]*[a-y]|[a-z]")),
    );
    assert!(r.unsat_top_down || !r.guaranteed, "E1: {r:?}");
    let ab = |a: &str, b: &str| one_of(&[a.to_string(), b.to_string()]);
    let r = answers(
        &[],
        &and(&[
            format!("DataMinCardinality(2 :p {})", ab("a", "b")),
            format!("DataMinCardinality(2 :p {})", ab("b", "c")),
            "DataMaxCardinality(2 :p)".to_string(),
        ]),
    );
    assert!(r.unsat_top_down || !r.guaranteed, "R2: {r:?}");
}

/// R3: a product the check budget cuts loses the clash it would prove (P1 with one work
/// unit: the language's count is cut, so its capacity is unknown), and it is counted in
/// `string_check_incomplete`, which voids `completeness_guaranteed`.
#[test]
fn a_cut_product_is_signalled() {
    let _l = lock();
    let shape = format!("DataMinCardinality(677 :p {})", pat("[a-z]{2}"));
    let full = answers(&[], &shape);
    assert_eq!(full.string_check_incomplete, 0, "{full:?}");
    let _w = Var::set("RUSTDL_STRING_CHECK_WORK", "1");
    let cut = answers(&[], &shape);
    assert!(!cut.unsat_top_down, "a cut is never a clash: {cut:?}");
    assert!(cut.string_check_incomplete > 0, "{cut:?}");
    assert!(!cut.guaranteed, "{cut:?}");
    let onto = parse(&format!("SubClassOf(:A {shape})"));
    let (sat, stats) =
        owl_dl_reasoner::is_class_satisfiable_with_stats(&onto, "http://e/A").expect("sat");
    assert!(sat && stats.string_check_incomplete > 0, "{stats:?}");
}

// ─── the ABox must-fix cases (#722 §10, §10a) ─────────────────────────────────────

/// Every surface reads `body` as inconsistent (`consistent` true otherwise).
fn abox_consistency(body: &str) -> [bool; 4] {
    let onto = parse(body);
    let d = std::time::Duration::from_secs(30);
    let td = owl_dl_reasoner::classify_top_down_with_timeout(&onto, d).expect("classify");
    let n2 = owl_dl_reasoner::classify_n2_with_timeout(&onto, d).expect("classify n2");
    let realize = match owl_dl_reasoner::realize(&onto) {
        Ok(_) => true,
        Err(owl_dl_reasoner::ReasonError::Inconsistent) => false,
        Err(e) => panic!("realize: {e}"),
    };
    [
        owl_dl_reasoner::is_consistent(&onto).expect("consistent"),
        !td.stats().inconsistent,
        !n2.stats().inconsistent,
        realize,
    ]
}

const MAX_LEN_1: &str =
    r#"DatatypeRestriction(xsd:string xsd:maxLength "1"^^xsd:nonNegativeInteger)"#;

/// §10: `x : ≤1 p.string[maxLength 1]` with "a" and "b" is inconsistent (Konclude ∩
/// `HermiT`); one value, or "a" twice, is not.
#[test]
fn a_max_length_limit_counts_asserted_values() {
    let _l = lock();
    let limit = format!("ClassAssertion(DataMaxCardinality(1 :p {MAX_LEN_1}) :x)");
    let a = r#"DataPropertyAssertion(:p :x "a")"#;
    let b = r#"DataPropertyAssertion(:p :x "b")"#;
    assert_eq!(abox_consistency(&format!("{limit} {a} {b}")), [false; 4]);
    assert_eq!(abox_consistency(&format!("{limit} {a}")), [true; 4]);
    assert_eq!(abox_consistency(&format!("{limit} {a} {a}")), [true; 4]);
}

/// §10a: `≤1 p.xsd:token` (a derived type) globally and on the individual, and a
/// 676-word pattern key, each with two values in it. Twins: one value; a second value
/// outside the key ("c" is not two letters).
#[test]
fn derived_and_pattern_limits_count_asserted_values() {
    let _l = lock();
    let two = |k: &str, a: &str, b: &str| {
        format!("{k} DataPropertyAssertion(:p :x \"{a}\") DataPropertyAssertion(:p :x \"{b}\")")
    };
    let global = "SubClassOf(owl:Thing DataMaxCardinality(1 :p xsd:token))";
    let local = "ClassAssertion(DataMaxCardinality(1 :p xsd:token) :x)";
    let pattern = format!(
        "ClassAssertion(DataMaxCardinality(1 :p {}) :x)",
        pat("[a-z]{2}")
    );
    for k in [global, local] {
        assert_eq!(abox_consistency(&two(k, "a", "b")), [false; 4], "{k}");
        assert_eq!(
            abox_consistency(&format!("{k} DataPropertyAssertion(:p :x \"a\")")),
            [true; 4],
            "{k}"
        );
    }
    assert_eq!(abox_consistency(&two(&pattern, "ab", "cd")), [false; 4]);
    assert_eq!(abox_consistency(&two(&pattern, "ab", "c")), [true; 4]);
}

/// The sabotage for this stage's map entry: with the language keys left out of the
/// range map (`RUSTDL_STRING_LANG_COUNT=0`, stage 2's map), the `xsd:token` limit does not
/// ask for #344's check. Since #918 `data_case_split_risk` asks for the same check, and the
/// main tableau finds the two values without the map. With the check off as well, the
/// ontology reads consistent again.
#[test]
fn without_the_keys_in_the_map_only_the_case_split_check_finds_the_token_limit() {
    let _l = lock();
    let _off = Var::set("RUSTDL_STRING_LANG_COUNT", "0");
    let onto = parse(
        "SubClassOf(owl:Thing DataMaxCardinality(1 :p xsd:token)) \
         DataPropertyAssertion(:p :x \"a\") DataPropertyAssertion(:p :x \"b\")",
    );
    assert!(!owl_dl_reasoner::is_consistent(&onto).expect("consistent"));
    let _unchecked = Var::set("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY", "0");
    assert!(owl_dl_reasoner::is_consistent(&onto).expect("consistent"));
}

/// P4x: P4 off the saturation fast path (a disjunction), so classify decides `:A` by
/// probe. The wedge sees only the seeded pairwise disjointness of the keys, which the
/// triple passes, so its `Sat` must not be trusted: `p` is a string-conjunction role
/// (three keys), and `:A` is probed on the main tableau, whose per-node check clashes.
/// (`classify_n2` is not asserted: at its default 5 ms per pair the probe is cut,
/// flagged `incomplete`; at 1 s it is unsat.)
#[test]
fn p4x_a_triple_off_the_fast_path_is_probed_on_the_main_tableau() {
    let _l = lock();
    for third in [
        pat("[b-z][a-z]*[a-y]|[a-z]"),
        one_of(&["a".into(), "c".into()]),
    ] {
        let first = if third.starts_with("DataOneOf") {
            [
                one_of(&["a".into(), "b".into()]),
                one_of(&["b".into(), "c".into()]),
            ]
        } else {
            [pat("a[a-z]*"), pat("[a-z]*z")]
        };
        let onto = parse(&format!(
            "{FUNCTIONAL}\nSubClassOf(:C ObjectAllValuesFrom(:r :D))\nSubClassOf(:A {})",
            and(&[
                format!("DataSomeValuesFrom(:p {})", first[0]),
                format!("DataSomeValuesFrom(:p {})", first[1]),
                format!("DataSomeValuesFrom(:p {third})"),
                "ObjectUnionOf(:C :D)".to_string(),
            ])
        ));
        let a = "http://e/A";
        assert!(!owl_dl_reasoner::is_class_satisfiable(&onto, a).expect("sat"));
        let c = owl_dl_reasoner::classify_top_down_with_timeout(
            &onto,
            std::time::Duration::from_secs(30),
        )
        .expect("classify");
        assert!(
            c.unsatisfiable_classes().contains(&a),
            "{third}: classify trusted the wedge"
        );
    }
}

/// P13 (per-node negation, nothing pairwise decides it): one functional value in
/// `a[a-z]*` and in `[a-z]*z` lies in `a[a-z]*z` (their meet, exactly), which the `∀`
/// complement excludes. No pair of the three keys is disjoint or nested, so only the
/// conjunction check sees it. N13: excluding only `ab[a-z]*z` leaves "az" (`HermiT`: sat).
#[test]
fn p13_n13_a_negated_key_against_a_meet() {
    let _l = lock();
    let shape = |excluded: &str| {
        and(&[
            format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
            format!("DataSomeValuesFrom(:p {})", pat("[a-z]*z")),
            format!("DataAllValuesFrom(:p DataComplementOf({}))", pat(excluded)),
        ])
    };
    assert_sat("N13", &[FUNCTIONAL], &shape("ab[a-z]*z"));
    assert_unsat("P13", &[FUNCTIONAL], &shape("a[a-z]*z"));
}

// ---- #722 stage 3b review (F2): the per-node check's dependency set. ----
//
// The clash must carry the deps of every label it used. Here the negated key comes from a
// disjunct, so the clash depends on that branch; with empty deps the search would not
// backtrack into the other disjunct (`D`, which leaves the value free) and would read a
// false unsat. `HermiT`: sat on every one. Both disjunct orders are pinned, since the
// search tries the first one first.

fn dep_lang(order_d_first: bool) -> String {
    let all_not = format!(
        "DataAllValuesFrom(:p DataComplementOf({}))",
        pat("a[a-z]*z")
    );
    let or = if order_d_first {
        format!("ObjectUnionOf(:D {all_not})")
    } else {
        format!("ObjectUnionOf({all_not} :D)")
    };
    and(&[
        format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
        format!("DataAllValuesFrom(:p {})", pat("[a-z]*z")),
        or,
    ])
}

fn dep_set(order_d_first: bool) -> String {
    let all_not = r#"DataAllValuesFrom(:p DataComplementOf(DataOneOf("b" "c")))"#;
    let or = if order_d_first {
        format!("ObjectUnionOf(:D {all_not})")
    } else {
        format!("ObjectUnionOf({all_not} :D)")
    };
    and(&[
        r#"DataSomeValuesFrom(:p DataOneOf("a" "b" "c"))"#.to_string(),
        r#"DataAllValuesFrom(:p DataOneOf("b" "c" "d"))"#.to_string(),
        or,
    ])
}

/// `dep3_s`: `∃p.a[a-z]* ⊓ ∀p.[a-z]*z ⊓ (∀p.¬a[a-z]*z ⊔ D)`. The first disjunct empties
/// the value's conjunction; `D` does not, so `A` is sat.
#[test]
fn dep3_a_clash_in_a_disjunct_backtracks_to_the_other() {
    let _g = lock();
    assert_sat("dep3_s", &[], &dep_lang(false));
    assert_sat("dep3r_s", &[], &dep_lang(true));
}

/// `deps3`: the same over finite sets (the `Set`-only fold): `{a,b,c} ∩ {b,c,d} ∖ {b,c}`
/// is empty on the first disjunct only.
#[test]
fn deps3_a_set_clash_in_a_disjunct_backtracks_to_the_other() {
    let _g = lock();
    assert_sat("deps3", &[], &dep_set(false));
    assert_sat("deps4", &[], &dep_set(true));
}

/// `depn2`: two disjunctions, each with a refuting branch (`∀p.¬[a-z]+` or `C`; the
/// `dep3` one or `D`): sat through `C` and `D`.
#[test]
fn depn2_two_disjunctions_each_backtrack() {
    let _g = lock();
    let first = format!(
        "ObjectUnionOf(DataAllValuesFrom(:p DataComplementOf({})) :C)",
        pat("[a-z]+")
    );
    assert_sat("depn2", &[], &and(&[first, dep_lang(false)]));
}

/// `depo1`: the clash sits on an `r`-successor, its negated key from a `∀r` disjunct on
/// the root: sat through `D`.
#[test]
fn depo1_a_successor_clash_backtracks_to_the_root_disjunct() {
    let _g = lock();
    let succ = and(&[
        format!("DataSomeValuesFrom(:p {})", pat("a[a-z]*")),
        format!("DataAllValuesFrom(:p {})", pat("[a-z]*z")),
    ]);
    let or = format!(
        "ObjectUnionOf(ObjectAllValuesFrom(:r DataAllValuesFrom(:p DataComplementOf({}))) :D)",
        pat("a[a-z]*z")
    );
    assert_sat(
        "depo1",
        &[],
        &and(&[format!("ObjectSomeValuesFrom(:r {succ})"), or]),
    );
}

// ---- #722 stage 3b review (F3): the cut signal on every surface. ----

/// `x : ≥677 p.[a-z]{2}` (677 values in a 676-word language: inconsistent, `HermiT`).
/// Under `RUSTDL_STRING_CHECK_WORK=1` the count is cut, so each surface misses the clash
/// and must say so: `consistent`, `realize`, the subclass and instance queries
/// (`string_check_incomplete > 0`). At the default budget each decides it, unsignalled.
#[test]
fn a_cut_is_signalled_on_consistent_realize_and_the_queries() {
    let _l = lock();
    let shape = format!("DataMinCardinality(677 :p {})", pat("[a-z]{2}"));
    let abox = parse(&format!("ClassAssertion({shape} :x)"));
    let tbox = parse(&format!("SubClassOf(:A {shape})"));
    // `x : A` with `A` unsat: inconsistent at the default budget.
    let typed = parse(&format!(
        "SubClassOf(:A {shape})\nClassAssertion(:A :x)\nClassAssertion(:C :x)"
    ));
    let (a, d) = ("http://e/A", "http://e/D");
    let x = "http://e/x";

    // The default budget decides each one.
    let (cons, stats) = owl_dl_reasoner::is_consistent_with_stats(&abox).expect("consistent");
    assert!(!cons && stats.string_check_incomplete == 0, "{stats:?}");
    assert!(
        matches!(
            owl_dl_reasoner::classify_property_hierarchies(&abox),
            Err(owl_dl_reasoner::ReasonError::Inconsistent)
        ),
        "property hierarchies decide it"
    );
    let (sub, stats) = owl_dl_reasoner::is_subclass_of_with_stats(&tbox, a, d).expect("subclass");
    assert!(sub && stats.string_check_incomplete == 0, "{stats:?}");

    let _w = Var::set("RUSTDL_STRING_CHECK_WORK", "1");
    let (cons, stats) = owl_dl_reasoner::is_consistent_with_stats(&abox).expect("consistent");
    assert!(cons, "a cut is never a clash: {stats:?}");
    assert!(stats.string_check_incomplete > 0, "consistent: {stats:?}");
    assert!(!stats.completeness_guaranteed(), "consistent: {stats:?}");

    let real = owl_dl_reasoner::realize(&abox).expect("realize: a cut is never a clash");
    assert!(real.string_check_incomplete() > 0, "realize: {real:?}");

    // #735/#736: property-hierarchy decides the KB's consistency too.
    let hier = owl_dl_reasoner::classify_property_hierarchies(&abox)
        .expect("property hierarchies: a cut is never a clash");
    assert!(
        hier.string_check_incomplete > 0,
        "property hierarchies: {hier:?}"
    );
    assert!(
        hier.object.string_check_incomplete() > 0,
        "object side: {hier:?}"
    );
    let obj = owl_dl_reasoner::classify_object_property_hierarchy(&abox).expect("object side");
    assert!(
        obj.string_check_incomplete() > 0,
        "object hierarchy: {obj:?}"
    );

    let (sub, stats) = owl_dl_reasoner::is_subclass_of_with_stats(&tbox, a, d).expect("subclass");
    assert!(!sub, "a cut is never a clash: {stats:?}");
    assert!(stats.string_check_incomplete > 0, "subclass: {stats:?}");
    assert!(!stats.completeness_guaranteed(), "subclass: {stats:?}");

    // `x : A` with `A` unsat makes the KB inconsistent, so `x ∈ D` would hold vacuously;
    // the cut misses that, and must say so.
    let (inst, flags) = owl_dl_reasoner::is_instance_of_reporting(&typed, d, x).expect("instance");
    assert!(!inst, "{flags:?}");
    assert!(flags.string_check_incomplete > 0, "instance: {flags:?}");
    let (members, flags) =
        owl_dl_reasoner::instances_of_reporting(&typed, "http://e/C").expect("instances");
    assert!(members.iter().any(|m| m == x), "{members:?}");
    assert!(flags.string_check_incomplete > 0, "instances: {flags:?}");
}

/// #737 review R2: the class-expression queries carry the cut too. `A ⊑ ≥677 p.[a-z]{2}`:
/// `sat-expr A` is "unsatisfiable" and `subclass-expr A D` "yes" at the default budget;
/// at one work unit both miss it and report `string_check_incomplete > 0` with
/// `completeness_guaranteed: false`. `instances-expr C` on `x : A ⊓ C` reports the cut
/// in its lazy consistency check.
#[test]
fn a_cut_is_signalled_on_the_class_expression_queries() {
    use horned_owl::model::Build;
    let _l = lock();
    let shape = format!("DataMinCardinality(677 :p {})", pat("[a-z]{2}"));
    let tbox = parse(&format!("SubClassOf(:A {shape})"));
    let typed = parse(&format!(
        "SubClassOf(:A {shape})\nClassAssertion(:A :x)\nClassAssertion(:C :x)"
    ));
    let build: Build<RcStr> = Build::new();
    let class = |iri: &str| horned_owl::model::ClassExpression::Class(build.class(iri));
    let (a, c, d) = (
        class("http://e/A"),
        class("http://e/C"),
        class("http://e/D"),
    );

    let sat = owl_dl_reasoner::class_expression_satisfiable(&tbox, &a).expect("sat-expr");
    assert!(
        !sat.holds() && sat.string_check_incomplete() == 0,
        "{sat:?}"
    );
    let sub = owl_dl_reasoner::class_expression_entailed_subclass(&tbox, &a, &d).expect("subclass");
    assert!(sub.holds() && sub.string_check_incomplete() == 0, "{sub:?}");

    let _w = Var::set("RUSTDL_STRING_CHECK_WORK", "1");
    let sat = owl_dl_reasoner::class_expression_satisfiable(&tbox, &a).expect("sat-expr");
    assert!(sat.holds(), "a cut is never a clash: {sat:?}");
    assert!(sat.string_check_incomplete() > 0, "sat-expr: {sat:?}");
    assert!(!sat.completeness_guaranteed(), "sat-expr: {sat:?}");
    let sub = owl_dl_reasoner::class_expression_entailed_subclass(&tbox, &a, &d).expect("subclass");
    assert!(!sub.holds(), "a cut is never a clash: {sub:?}");
    assert!(sub.string_check_incomplete() > 0, "subclass-expr: {sub:?}");
    assert!(!sub.completeness_guaranteed(), "subclass-expr: {sub:?}");
    let inst = owl_dl_reasoner::class_expression_instances(&typed, &c).expect("instances");
    assert!(
        inst.string_check_incomplete() > 0,
        "instances-expr: {inst:?}"
    );
    assert!(!inst.completeness_guaranteed(), "instances-expr: {inst:?}");
}
