//! #698: horned-owl 7's OFN and Manchester readers refuse a class expression nested more than
//! 128 levels deep. The error is loud (rc 1), and rustdl adds a hint: the OWL/XML and RDF/XML
//! readers have no such limit. Each fixture is `A ⊑ ∃r.∃r.…∃r.B` with `B ⊑ ⊥`, so `A` is
//! unsatisfiable whenever the file is read.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

const X: &str = "http://ex/#";

/// A per-test fixture file, removed on drop.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str, src: &str) -> Self {
        let path =
            std::env::temp_dir().join(format!("rustdl-nesting-{}-{name}", std::process::id()));
        std::fs::write(&path, src).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn ofn(depth: usize) -> String {
    let mut ce = format!("<{X}B>");
    for _ in 0..depth {
        ce = format!("ObjectSomeValuesFrom(<{X}r> {ce})");
    }
    format!(
        "Prefix(:=<{X}>)\nOntology(<http://ex/o>\nDeclaration(Class(:A))\nDeclaration(Class(:B))\n\
         Declaration(ObjectProperty(:r))\nSubClassOf(:A {ce})\n\
         SubClassOf(:B <http://www.w3.org/2002/07/owl#Nothing>)\n)\n"
    )
}

fn owx(depth: usize) -> String {
    let mut ce = format!(r#"<Class IRI="{X}B"/>"#);
    for _ in 0..depth {
        ce = format!(
            r#"<ObjectSomeValuesFrom><ObjectProperty IRI="{X}r"/>{ce}</ObjectSomeValuesFrom>"#
        );
    }
    format!(
        r#"<?xml version="1.0"?>
<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="http://ex/o">
<Declaration><Class IRI="{X}A"/></Declaration>
<Declaration><Class IRI="{X}B"/></Declaration>
<Declaration><ObjectProperty IRI="{X}r"/></Declaration>
<SubClassOf><Class IRI="{X}A"/>{ce}</SubClassOf>
<SubClassOf><Class IRI="{X}B"/><Class IRI="http://www.w3.org/2002/07/owl#Nothing"/></SubClassOf>
</Ontology>
"#
    )
}

fn omn(depth: usize) -> String {
    let mut ce = format!("<{X}B>");
    for _ in 0..depth {
        ce = format!("(<{X}r> some {ce})");
    }
    format!(
        "Prefix: : <{X}>\nOntology: <http://ex/o>\nObjectProperty: <{X}r>\n\
         Class: <{X}B>\n    SubClassOf: owl:Nothing\nClass: <{X}A>\n    SubClassOf: {ce}\n"
    )
}

/// `rustdl sat FILE A` with no inherited `RUSTDL_*` settings.
fn sat(f: &Fixture) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    cmd.args(["sat", f.0.to_str().unwrap(), &format!("{X}A")])
        .output()
        .unwrap()
}

/// At 129 levels the OFN and Manchester readers refuse the file: a non-zero exit, horned-owl's
/// message, and the hint that names the formats without the limit.
#[test]
fn past_the_limit_the_error_carries_the_hint() {
    for (name, src) in [("d129.ofn", ofn(129)), ("d129.omn", omn(129))] {
        let f = Fixture::new(name, &src);
        let out = sat(&f);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success(), "{name}: {err}");
        assert!(
            err.contains("nested more than 128 levels deep"),
            "{name}: {err}"
        );
        assert!(
            err.contains("#698") && err.contains("OWL/XML"),
            "{name}: {err}"
        );
    }
}

/// At the limit the OFN reader reads the file, and no hint is printed. The same 129-level
/// content as OWL/XML is read too, as the hint says.
#[test]
fn at_the_limit_and_in_owl_xml_the_file_is_read() {
    for (name, src) in [("d128.ofn", ofn(128)), ("d129.owx", owx(129))] {
        let f = Fixture::new(name, &src);
        let out = sat(&f);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {err}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "unsat",
            "{name}"
        );
        assert!(!err.contains("#698"), "{name}: {err}");
    }
}

/// The command runs on a spawned thread whose stack grows with the input, not on the main
/// thread (whose stack is 1 MiB on Windows, where a debug build overflowed at 129 levels).
/// Emulated here with a 1 MiB main stack (`ulimit -s 1024`): the files still read. A
/// 3,000-level OWL/XML file overflows a 1 MiB stack in conversion, so it fails without the
/// spawned thread.
#[cfg(unix)]
#[test]
fn a_small_main_stack_does_not_matter() {
    for (name, src) in [
        ("m128.ofn", ofn(128)),
        ("m129.owx", owx(129)),
        ("m3000.owx", owx(3000)),
    ] {
        let f = Fixture::new(name, &src);
        let mut cmd = Command::new("sh");
        for (k, _) in std::env::vars() {
            if k.starts_with("RUSTDL_") {
                cmd.env_remove(k);
            }
        }
        let out = cmd
            .arg("-c")
            .arg("ulimit -s 1024 && exec \"$0\" sat \"$1\" \"$2\"")
            .arg(env!("CARGO_BIN_EXE_rustdl"))
            .arg(&f.0)
            .arg(format!("{X}A"))
            .output()
            .unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {:?} {err}", out.status);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "unsat",
            "{name}"
        );
    }
}
