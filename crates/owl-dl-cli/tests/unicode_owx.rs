//! #851: compare all four prefix configurations and both spellings
//! against the same independently checked `HermiT` answers.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const A: &str = "http://ex.org/u/A";
const OTHER: &str = "http://ex.org/ns/:A";
const B: &str = "http://ex.org/B";
const X: &str = "http://ex.org/X";

fn run(file: &str, cmd: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/owx-unicode")
        .join(format!("{file}.owx"));
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(cmd)
        .arg(path)
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success(), "{file}: {out:?}");
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn classify(file: &str, bottom: &[&str], edges: &[(&str, &str)]) {
    let v: Value = serde_json::from_str(&run(file, "classify", &["--json"])).unwrap();
    assert_eq!(v["consistent"], true, "{file}");
    assert_eq!(v["unsatisfiable"], json!(bottom), "{file}");
    assert_eq!(v["direct_subsumptions"], json!(edges), "{file}");
    assert_eq!(v["equivalent_groups"], json!([]));
    assert_eq!(v["completeness_guaranteed"], true);
    assert_eq!(v["dropped"], json!({}));
    assert_eq!(v["incomplete"], false);
}

macro_rules! cases {
    ($module:ident, $prefix:literal, $form:literal) => {
        mod $module {
            use super::*;

            #[test]
            fn consistent() {
                let f = concat!($prefix, "-inconsistent-", $form);
                classify(f, &[B, A], &[]);
                assert_eq!(run(f, "consistent", &[]), "consistent");
            }

            #[test]
            fn other_namespace_stays_satisfiable() {
                let f = concat!($prefix, "-fp-", $form);
                classify(f, &[], &[(A, B)]);
                assert_eq!(run(f, "sat", &[OTHER]), "sat");
                assert!(run(f, "explain", &[OTHER, B]).contains(" : no"));
            }

            #[test]
            fn empty_class() {
                let f = concat!($prefix, "-miss-", $form);
                classify(f, &[A], &[]);
                assert_eq!(run(f, "sat", &[A]), "unsat");
            }

            #[test]
            fn role_domain() {
                let f = concat!($prefix, "-role-", $form);
                classify(f, &[], &[(X, B)]);
                assert_eq!(run(f, "subclass", &[X, B]), "yes");
            }
        }
    };
}

// éa and 猫aa previously resolved through the shorter prefixes é and 猫.
// A lone é split a UTF-8 character. The ASCII pair is the negative control.
cases!(accent_short, "accent", "short");
cases!(accent_full, "accent", "full");
cases!(japan_short, "japan", "short");
cases!(japan_full, "japan", "full");
cases!(single_short, "single", "short");
cases!(single_full, "single", "full");
cases!(ascii_short, "ascii", "short");
cases!(ascii_full, "ascii", "full");
