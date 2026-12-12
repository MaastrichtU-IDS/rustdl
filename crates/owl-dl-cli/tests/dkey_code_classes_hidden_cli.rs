//! The coded `DKey`-disjointness bit classes (`urn:rustdl-dkey:code:…`, minted by
//! `seed_coded_family` in `owl-dl-core/src/convert.rs`) are internal and must never
//! reach a CLI surface. With the coded path forced on (`RUSTDL_DKEY_DISJOINT_CODE_MIN=0`)
//! every surface below is run on three `dkey_coding` canaries (small ones: the 100-value
//! `neg_functional_wide` spends ~45 s in `individuals` on main already, a debug-build
//! cost CI should not pay), and its stdout and stderr
//! must not mention any `urn:rustdl-dkey` IRI. A control checks the bit classes are
//! really minted on these inputs; without it a clean grep would prove nothing.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../owl-dl-reasoner/tests/fixtures/dkey_coding")
        .join(format!("{name}.ofn"))
}

fn run(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .args(args)
        .env("RUSTDL_DKEY_DISJOINT_CODE_MIN", "0")
        .output()
        .unwrap();
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn no_surface_mentions_a_bit_class() {
    let c = "http://e#C";
    let d = "http://e#D";
    for name in [
        "unsat_tbox_two_values",
        "neg_max_cardinality_two",
        "pos_functional_two_values",
    ] {
        let f = fixture(name);
        let f = f.to_str().unwrap();
        for args in [
            vec!["classify", "--json", f],
            vec!["classify", f],
            vec!["realize", "--json", f],
            vec!["consistent", "--json", f],
            vec!["disjoint", "--json", f],
            vec!["individuals", "--json", f],
            vec!["property-values", "--json", f],
            vec!["explain", f, c, d],
            vec!["sat", f, c],
            vec!["instances", f, c],
        ] {
            let out = run(&args);
            assert!(
                !out.contains("urn:rustdl-dkey"),
                "{name}: `{}` mentions a DKey IRI:\n{out}",
                args[0]
            );
        }
    }
}

/// Control: the coded path does mint bit classes on these inputs (`tbox-stats` is not a
/// reporting surface, so count them through the core crate instead).
#[test]
fn control_the_bit_classes_are_minted() {
    let src = std::fs::read_to_string(fixture("neg_functional_wide")).unwrap();
    let mut r = std::io::Cursor::new(src);
    let (o, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = horned_owl::io::ofn::reader::read(&mut r, horned_owl::io::ParserConfiguration::default())
        .unwrap();
    // The default threshold (64) codes this 100-value family without any env var.
    let ir = owl_dl_core::convert::convert_ontology(&o).unwrap();
    let n = ir
        .vocabulary
        .classes()
        .filter(|(_, iri)| iri.starts_with("urn:rustdl-dkey:code:"))
        .count();
    assert!(n > 0, "no bit classes minted");
}
