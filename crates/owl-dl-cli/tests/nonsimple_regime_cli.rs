//! #674 at the defaults: the encoding (#671 PR 5) and the regime lift (`RUSTDL_NONSIMPLE_REGIME`,
//! on by default since #674) together let the tableau's blocking regime (#664) admit an ontology
//! with role chains or transitive roles.
//!
//! The fixtures are `nonsimple_tableau`'s:
//! - `par1t`, `inv1t` and `nc1t` are #664's shapes plus an unrelated `Transitive(:tt)`, which used
//!   to take them out of the regime;
//! - `ch2`, `ch3` and `ch2_trans` are the chain family from Fable's #682 review.
//!
//! Before #674, the default per-pair surfaces read unsat classes satisfiable on all six, with no
//! signal. Every verdict below is `HermiT`'s (2026-12-08).
//!
//! The helper removes every inherited `RUSTDL_*` and sets nothing, so these run at the defaults.
//! The flag arms are pinned in `nonsimple_tableau_cli.rs`.
#![allow(clippy::unwrap_used)]

use std::process::{Command, Output};

const EX: &str = "http://ex/#";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";

/// `(fixture, HermiT's unsatisfiable classes)`. Every other declared class is satisfiable.
const CASES: &[(&str, &[&str])] = &[
    ("par1t", &["Q"]),
    ("inv1t", &["A", "G", "P", "Q", "X"]),
    ("nc1t", &["Q"]),
    ("ch2", &["G2", "P", "Q", "X"]),
    ("ch3", &["G2", "P", "Q", "X"]),
    ("ch2_trans", &["G2", "P", "Q", "X"]),
];

fn fixture(name: &str) -> String {
    format!(
        "{}/tests/fixtures/nonsimple_tableau/{name}.ofn",
        env!("CARGO_MANIFEST_DIR")
    )
}

/// The classes the fixture declares, in file order.
fn declared(path: &str) -> Vec<String> {
    let src = std::fs::read_to_string(path).unwrap();
    src.split("Declaration(Class(:")
        .skip(1)
        .map(|s| s.split(')').next().unwrap().to_string())
        .collect()
}

/// One `rustdl` call at the defaults: every inherited `RUSTDL_*` removed, nothing set.
fn rustdl(args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd.args(args).output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn stdout(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

/// `sat C`, `subclass C owl:Nothing` and `explain C owl:Nothing` each give `HermiT`'s verdict
/// on every declared class: unsatisfiable exactly for `HermiT`'s unsat classes. Every mismatch
/// is collected before the assertion, so a regression names each fixture it reaches (with
/// `RUSTDL_NONSIMPLE_REGIME` off by default, all six fail).
#[test]
fn the_per_pair_surfaces_match_hermit_at_the_defaults() {
    let mut wrong = Vec::new();
    for &(fx, hermit) in CASES {
        let path = fixture(fx);
        let classes = declared(&path);
        assert!(
            hermit.iter().all(|h| classes.iter().any(|c| c == h)),
            "{fx}: {classes:?}"
        );
        for c in &classes {
            let iri = format!("{EX}{c}");
            let want = hermit.contains(&c.as_str());
            let sat = stdout(&rustdl(&["sat", &path, &iri]));
            if sat != if want { "unsat" } else { "sat" } {
                wrong.push(format!("{fx} sat {c}: {sat}"));
            }
            let sub = stdout(&rustdl(&["subclass", &path, &iri, NOTHING]));
            if sub != if want { "yes" } else { "no" } {
                wrong.push(format!("{fx} subclass {c} ⊑ ⊥: {sub}"));
            }
            let explain = stdout(&rustdl(&["explain", &path, &iri, NOTHING]));
            // The verdict line is `C ⊑ owl:Nothing : <verdict> — answered by …`; the verdict
            // must be exactly `yes` or `no`, so `unknown` never passes.
            let verdict = explain
                .lines()
                .next()
                .and_then(|l| l.strip_prefix(&format!("{iri} ⊑ {NOTHING} : ")))
                .and_then(|rest| rest.split_whitespace().next());
            if verdict != Some(if want { "yes" } else { "no" }) {
                wrong.push(format!("{fx} explain {c} ⊑ ⊥: {explain}"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "not HermiT's verdict:\n{}",
        wrong.join("\n")
    );
}

/// The #661 residual, recorded, not endorsed: `classify` still misses some of these unsat
/// classes at the defaults. The unsat probe trusts the wedge's label model, and the wedge's own
/// pair blocking has the same defect the tableau had (#661). With that trust removed
/// (`RUSTDL_UNSAT_VIA_LABELS=0`, the wedge off, or `RUSTDL_CLASSIFY_VERIFY_REFUTATIONS=1`),
/// `classify` gives `HermiT`'s set on all six. Measured at 40250ef0 with the regime on:
/// `par1t` misses `Q`; `inv1t`, `ch2`, `ch3` and `ch2_trans` miss `P` and `Q`; `nc1t` is
/// complete.
///
/// What this pins is what must hold now: no false unsat class, and no
/// `completeness_guaranteed` (a caller can tell the closure is not guaranteed). When #661 is
/// fixed, `classify` should give `HermiT`'s set here, and this test should then assert equality.
#[test]
fn classify_is_sound_and_withholds_its_guarantee_on_the_661_residual() {
    for &(fx, hermit) in CASES {
        let path = fixture(fx);
        let out = rustdl(&["classify", "--json", "--pair-timeout-ms", "10000", &path]);
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let unsat: Vec<String> = v["unsatisfiable"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap().trim_start_matches(EX).to_string())
            .collect();
        for u in &unsat {
            assert!(hermit.contains(&u.as_str()), "{fx}: false unsat {u}");
        }
        assert_eq!(v["completeness_guaranteed"], false, "{fx}: {v}");
    }
}

/// `consistent --json` on `fixture` plus `ClassAssertion(:class :abx)` for a fresh individual,
/// with `env` on top of the defaults: `(consistent, relies_on_trusted_consistency)`.
fn consistent_with(fx: &str, class: &str, env: &[(&str, &str)]) -> (bool, bool) {
    let src = std::fs::read_to_string(fixture(fx)).unwrap();
    let end = src.trim_end().rfind(')').unwrap();
    let path = std::env::temp_dir().join(format!(
        "rustdl-regime-abox-{}-{fx}-{class}-{}.ofn",
        std::process::id(),
        env.len()
    ));
    std::fs::write(
        &path,
        format!(
            "{}Declaration(NamedIndividual(:abx)) ClassAssertion(:{class} :abx)\n)\n",
            &src[..end]
        ),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    let out = cmd
        .args(["consistent", "--json", path.to_str().unwrap()])
        .envs(env.iter().copied())
        .output()
        .unwrap();
    let _ = std::fs::remove_file(&path);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| {
        panic!(
            "{fx} {class} {env:?}: {e}: {}",
            String::from_utf8_lossy(&out.stderr)
        )
    });
    (
        v["consistent"].as_bool().unwrap(),
        v["relies_on_trusted_consistency"].as_bool().unwrap(),
    )
}

/// A `HermiT`-satisfiable class of each fixture (`HermiT`: the `ABox` with it is consistent).
const SAT_CLASS: &[(&str, &str)] = &[
    ("par1t", "K"),
    ("inv1t", "D"),
    ("nc1t", "X0"),
    ("ch2", "W"),
    ("ch3", "W"),
    ("ch2_trans", "W"),
];

/// Fable's review of #702: the `ABox` surface. An individual typed with the fixture's unsat
/// class `Q` makes the KB inconsistent (`HermiT`, 2026-12-10); one typed with a satisfiable
/// class does not.
///
/// - On the main tableau (`RUSTDL_WEDGE_CONSISTENCY=0`, the lift at its default), all six give
///   `HermiT`'s verdict. With `RUSTDL_NONSIMPLE_REGIME=0` too, `par1t`, `inv1t`, `ch2`, `ch3`
///   and `ch2_trans` read `consistent`.
/// - At the defaults, `par1t` and `nc1t` give `HermiT`'s verdict. On `inv1t`, `ch2`, `ch3` and
///   `ch2_trans` the consistency wedge's model is trusted and the answer is `consistent`, the
///   same #661 residual as `classify`'s (and the same with the regime off). Recorded, not
///   endorsed: what is pinned is the signal, `relies_on_trusted_consistency: true`. When #661 is
///   fixed this should assert `HermiT`'s verdict on all six.
#[test]
fn an_individual_in_an_unsat_class_makes_the_kb_inconsistent() {
    let main_tableau = [("RUSTDL_WEDGE_CONSISTENCY", "0")];
    let mut wrong = Vec::new();
    for &(fx, sat_class) in SAT_CLASS {
        let (c, _) = consistent_with(fx, "Q", &main_tableau);
        if c {
            wrong.push(format!("{fx} Q(abx), main tableau: consistent"));
        }
        let (c, trusted) = consistent_with(fx, "Q", &[]);
        let residual = matches!(fx, "inv1t" | "ch2" | "ch3" | "ch2_trans");
        if c && !(residual && trusted) {
            wrong.push(format!(
                "{fx} Q(abx), defaults: consistent, trusted={trusted}"
            ));
        }
        for env in [&main_tableau[..], &[]] {
            if !consistent_with(fx, sat_class, env).0 {
                wrong.push(format!("{fx} {sat_class}(abx) {env:?}: inconsistent"));
            }
        }
    }
    assert!(
        wrong.is_empty(),
        "not HermiT's verdict:\n{}",
        wrong.join("\n")
    );
}
