//! Canaries for the coded `DKey`-disjointness seeding (`RUSTDL_DKEY_DISJOINT_CODE_MIN`).
//!
//! In a role component whose values can be merged (a functional data property, a
//! `≤n`/`=n` data cardinality, a functional super-property), conversion must make every
//! two distinct single values disjoint. It used to seed one `DisjointClasses` per pair,
//! `k(k−1)/2` axioms, which ran `ore_ont_4572` and `ore_ont_8445` out of memory. Families
//! of at least `code_min` distinct string / boolean / anyURI / langString values are now
//! seeded through a binary code (`⌈log₂ k⌉` disjoint bit-class pairs, `key ⊑ bit`), which
//! entails exactly the same disjointness. See `seed_coded_family` in
//! `owl-dl-core/src/convert.rs`.
//!
//! ## Negatives first
//!
//! Disjointness ADDS clashes, so a wrong code is a false inconsistency (an FP), not a
//! miss: two keys of the SAME value given different codes. The `neg_*` fixtures pin
//! that direction (the same value spelled twice, a language tag in two cases, integer
//! `1` against decimal `1.0`, two subjects sharing a value); the `pos_*` fixtures pin
//! that every merge route still clashes.
//!
//! Every fixture runs three ways: the coded path forced on (`code_min = 0`), forced
//! off (`code_min` huge, the old pairwise axioms) and the default. All three must
//! give the fixture's verdict. The verdicts are adjudicated by Konclude AND HermiT
//! (they agree on all 24; `fixtures/dkey_coding/ORACLE.tsv` records each verdict):
//! `neg_*` consistent, `pos_*` inconsistent, `unsat_*` consistent with `:C`
//! unsatisfiable and `:D` satisfiable. `fixtures/dkey_coding/gen_canaries.py` generates
//! them.

#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

const KEY: &str = "RUSTDL_DKEY_DISJOINT_CODE_MIN";
const CODE_PREFIX: &str = "urn:rustdl-dkey:code:";
/// Every test here reads or sets `KEY`.
static ENV_MUTEX: Mutex<()> = Mutex::new(());

/// Sets `KEY` (or unsets it for `None`) and restores the prior value on drop.
struct EnvGuard(Option<std::ffi::OsString>);

impl EnvGuard {
    #[allow(unsafe_code)]
    fn set(v: Option<&str>) -> Self {
        let prior = std::env::var_os(KEY);
        // SAFETY: every mutation in this file happens while ENV_MUTEX is held.
        unsafe {
            match v {
                Some(v) => std::env::set_var(KEY, v),
                None => std::env::remove_var(KEY),
            }
        }
        Self(prior)
    }
}

impl Drop for EnvGuard {
    #[allow(unsafe_code)]
    fn drop(&mut self) {
        // SAFETY: as above.
        unsafe {
            match &self.0 {
                Some(v) => std::env::set_var(KEY, v),
                None => std::env::remove_var(KEY),
            }
        }
    }
}

fn fixtures() -> Vec<PathBuf> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/dkey_coding");
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "ofn"))
        .collect();
    v.sort();
    assert_eq!(v.len(), 24, "fixture count");
    v
}

fn load(p: &Path) -> SetOntology<RcStr> {
    let mut r = std::io::Cursor::new(std::fs::read_to_string(p).unwrap());
    let (o, _): (SetOntology<RcStr>, _) = read_ofn(&mut r, ParserConfiguration::default()).unwrap();
    o
}

fn stem(p: &Path) -> String {
    p.file_stem().unwrap().to_string_lossy().into_owned()
}

/// How many bit classes conversion minted.
fn code_classes(o: &SetOntology<RcStr>) -> usize {
    let ir = owl_dl_core::convert::convert_ontology(o).unwrap();
    ir.vocabulary
        .classes()
        .filter(|(_, iri)| iri.starts_with(CODE_PREFIX))
        .count()
}

const MODES: [(&str, Option<&str>); 3] = [
    ("coded", Some("0")),
    ("pairwise", Some("1000000000")),
    ("default", None),
];

#[test]
fn every_fixture_keeps_its_oracle_verdict_coded_pairwise_and_default() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for f in fixtures() {
        let name = stem(&f);
        let onto = load(&f);
        for (mode, v) in MODES {
            let _env = EnvGuard::set(v);
            let consistent = owl_dl_reasoner::is_consistent(&onto).unwrap();
            let want = !name.starts_with("pos_");
            assert_eq!(consistent, want, "{name} [{mode}]: is_consistent");
            if name.starts_with("unsat_") {
                let c = owl_dl_reasoner::classify(&onto).unwrap();
                let unsat = c.unsatisfiable_classes();
                assert!(unsat.contains(&"http://e#C"), "{name} [{mode}]: C unsat");
                assert!(!unsat.contains(&"http://e#D"), "{name} [{mode}]: D sat");
            }
        }
    }
}

/// The instrument: the coded path really fires at `code_min = 0`, never at a huge
/// threshold, and at the default only on the 100-value `*_wide` families. Without this
/// the verdict test above could pass with the coded path dead.
#[test]
fn the_coded_path_fires_exactly_where_the_threshold_says() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    for f in fixtures() {
        let name = stem(&f);
        let onto = load(&f);
        let coded = {
            let _env = EnvGuard::set(Some("0"));
            code_classes(&onto)
        };
        let pairwise = {
            let _env = EnvGuard::set(Some("1000000000"));
            code_classes(&onto)
        };
        let default = {
            let _env = EnvGuard::set(None);
            code_classes(&onto)
        };
        // `pos_string_on_anyuri_range` has no merge-inducing role; every other fixture
        // has a merge component with ≥ 2 distinct single values.
        if name != "pos_string_on_anyuri_range" {
            assert!(coded > 0, "{name}: coded path did not fire at code_min=0");
        }
        assert_eq!(pairwise, 0, "{name}: coded path fired at a huge threshold");
        if name.ends_with("_wide") {
            assert!(default > 0, "{name}: 100 values must code at the default");
        } else {
            assert_eq!(default, 0, "{name}: a small family must stay pairwise");
        }
    }
}

/// The bit classes must never surface: classify (classes, unsat, equivalences,
/// subsumers) and realize, on every fixture, with the coded path forced on.
#[test]
fn bit_classes_never_reach_classify_or_realize_output() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let _env = EnvGuard::set(Some("0"));
    for f in fixtures() {
        let name = stem(&f);
        let onto = load(&f);
        let c = owl_dl_reasoner::classify(&onto).unwrap();
        let mut seen: Vec<String> = c.classes().to_vec();
        seen.extend(c.unsatisfiable_classes().iter().map(|s| (*s).to_string()));
        for cls in c.classes() {
            seen.extend(c.equivalent_classes(cls).iter().map(|s| (*s).to_string()));
            seen.extend(c.direct_subsumers(cls).iter().map(|s| (*s).to_string()));
        }
        if let Ok(r) = owl_dl_reasoner::realize(&onto) {
            seen.push(format!("{r:?}"));
        }
        // Any `urn:rustdl-dkey` IRI, not just `code:`: a bit class minted outside the
        // `DKey` prefix would escape every existing filter, and this must catch that.
        for s in &seen {
            assert!(
                !s.contains("urn:rustdl-dkey"),
                "{name}: DKey class leaked: {s}"
            );
        }
    }
}

/// The backstop is a signal, never a silent cut: with the cap at 0 and the coded path
/// off, the functional component is skipped and recorded in `dropped`; with the default
/// cap nothing is recorded.
#[test]
fn the_pair_cap_records_what_it_skips() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let f = fixtures()
        .into_iter()
        .find(|p| stem(p) == "pos_functional_two_values")
        .unwrap();
    let onto = load(&f);
    let _env = EnvGuard::set(Some("1000000000"));
    let kind = owl_dl_core::convert::DKEY_PAIR_CAP_DROP_KIND;
    let ir = owl_dl_core::convert::convert_ontology(&onto).unwrap();
    assert!(
        !ir.dropped.by_kind().contains_key(kind),
        "default cap fired"
    );
    #[allow(unsafe_code)]
    // SAFETY: ENV_MUTEX is held; removed again below.
    unsafe {
        std::env::set_var("RUSTDL_DKEY_DISJOINT_PAIR_CAP", "0");
    }
    let ir = owl_dl_core::convert::convert_ontology(&onto).unwrap();
    let c = owl_dl_reasoner::classify(&onto).unwrap();
    #[allow(unsafe_code)]
    // SAFETY: as above.
    unsafe {
        std::env::remove_var("RUSTDL_DKEY_DISJOINT_PAIR_CAP");
    }
    assert!(
        ir.dropped.by_kind().get(kind).is_some_and(|&n| n >= 1),
        "{:?}",
        ir.dropped.by_kind()
    );
    assert!(
        !c.completeness_guaranteed(),
        "a capped component must void the guarantee"
    );
}

/// Two MULTI-value keys in one coded component (`∃p.{"x","y"} ⊓ ∃p.{"z","w"}`, p
/// functional) must still clash: the coded branch codes only the single values, and
/// the multi-value × multi-value pairs are its own pairwise loop. Konclude and HermiT:
/// exactly D and E unsatisfiable (HermiT adds G ≡ J, C ⊑ G). Without the pin, deleting that loop
/// failed no test and D silently read satisfiable with `dropped: {}` (Fable's review of
/// #715, F1).
#[test]
fn multi_value_keys_in_a_coded_component_still_clash() {
    let _lock = ENV_MUTEX
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let f = fixtures()
        .into_iter()
        .find(|p| stem(p) == "tbox_multivalue")
        .unwrap();
    let onto = load(&f);
    let e = |c: &str| format!("http://e#{c}");
    for (mode, v) in MODES {
        let _env = EnvGuard::set(v);
        let c = owl_dl_reasoner::classify(&onto).unwrap();
        let mut unsat: Vec<String> = c
            .unsatisfiable_classes()
            .iter()
            .map(|s| (*s).to_string())
            .collect();
        unsat.sort_unstable();
        assert_eq!(unsat, [e("D"), e("E")], "{mode}: unsatisfiable classes");
        // The oracles' other entailments that rustdl derives. `J ⊑ G` and `C ⊑ G` (two
        // merged multi-value successors forced onto their one common value) are a
        // PRE-EXISTING miss, identical on main with or without the code, and signalled:
        // `completeness_guaranteed: false`, `data_case_split_risk: true`. Not pinned here.
        for (sub, sup) in [("G", "J"), ("J", "H"), ("J", "I"), ("C", "J")] {
            assert!(c.is_subclass(&e(sub), &e(sup)), "{mode}: {sub} ⊑ {sup}");
        }
        assert!(!c.is_subclass(&e("G"), &e("C")), "{mode}: G ⋢ C");
        assert!(
            !c.completeness_guaranteed(),
            "{mode}: the J ⊑ G miss must stay signalled"
        );
    }
}
