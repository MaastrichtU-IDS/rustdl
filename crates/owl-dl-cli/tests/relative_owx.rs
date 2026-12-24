//! #854: `HermiT` comparisons for relative namespaces and both controls.
#![allow(clippy::unwrap_used)]
use serde_json::{Value, json};
use std::path::Path;
use std::process::Command;

const B: &str = "http://ex.org/B";
const X: &str = "http://ex.org/X";

fn run(file: &str, cmd: &str, args: &[&str]) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/owx-relative")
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
    ($module:ident, $prefix:literal, $form:literal, $iri:literal) => {
        mod $module {
            use super::*;
            const A: &str = $iri;

            #[test]
            fn inconsistent() {
                let f = concat!($prefix, "-inconsistent-", $form);
                let v: Value = serde_json::from_str(&run(f, "classify", &["--json"])).unwrap();
                assert_eq!(v["consistent"], false);
                assert_eq!(run(f, "consistent", &[]), "inconsistent");
            }

            #[test]
            fn subclass() {
                let f = concat!($prefix, "-sub-", $form);
                classify(f, &[], &[(A, B)]);
                assert!(run(f, "explain", &[A, B]).contains(" : yes"));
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

cases!(hash_relative, "hash", "relative", "http://ex.org/o#A");
cases!(hash_absolute, "hash", "absolute", "http://ex.org/o#A");
cases!(hash_direct, "hash", "direct", "http://ex.org/o#A");
cases!(q_relative, "q", "relative", "http://ex.org/o?A");
cases!(q_absolute, "q", "absolute", "http://ex.org/o?A");
cases!(q_direct, "q", "direct", "http://ex.org/o?A");
cases!(rel_relative, "rel", "relative", "http://ex.org/o/u/A");
cases!(rel_absolute, "rel", "absolute", "http://ex.org/o/u/A");
cases!(rel_direct, "rel", "direct", "http://ex.org/o/u/A");
cases!(empty_relative, "empty", "relative", "http://ex.org/o/A");
cases!(empty_absolute, "empty", "absolute", "http://ex.org/o/A");
cases!(empty_direct, "empty", "direct", "http://ex.org/o/A");
