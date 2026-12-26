//! Writing and checking `finite-model` certificates through the binary. The
//! fixtures and tampering cases are unit tests: `src/finite/certificate_tests.rs`.
#![allow(clippy::unwrap_used)]

use serde_json::{Value, json};
use std::{path::PathBuf, process::Command};

const ONTOLOGY: &str = "Prefix(:=<urn:t:>) Ontology(Declaration(Class(:Unused)) SubClassOf(:A :B) ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :b))";
const QUERY: [&str; 2] = ["urn:t:B", "urn:t:A"];
const SEARCH: [&str; 4] = ["--max-size", "3", "--timeout-ms", "10000"];

/// Files of one test. The name keeps parallel tests apart.
struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("certificate-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
    fn put(&self, name: &str, text: &[u8]) -> String {
        let path = self.0.join(name);
        std::fs::write(&path, text).unwrap();
        path.to_str().unwrap().to_owned()
    }
    fn run(&self, onto: &str, query: &[&str], options: &[&str]) -> (Option<i32>, String, String) {
        let file = self.put("onto.ofn", onto.as_bytes());
        let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
            .args(["finite-model", &file])
            .args(query)
            .args(options)
            .output()
            .unwrap();
        (
            out.status.code(),
            String::from_utf8(out.stdout).unwrap(),
            String::from_utf8(out.stderr).unwrap(),
        )
    }
    fn check(&self, onto: &str, query: &[&str], certificate: &[u8]) -> (Option<i32>, Value) {
        let file = self.put("in.json", certificate);
        let (code, out, err) = self.run(onto, query, &["--json", "--check-certificate", &file]);
        let value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out} {err}"));
        (code, value)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn written_certificate_checks_and_states_empty_extensions() {
    let dir = Dir::new("written");
    let file = dir.put("out.json", b"old");
    let write = [&SEARCH[..], &["--write-certificate", &file]].concat();
    let (code, out, err) = dir.run(ONTOLOGY, &QUERY, &write);
    assert_eq!(code, Some(0), "{err}");
    assert_eq!(out, "checked model of size 2 proves not subsumed\n");
    let bytes = std::fs::read(&file).unwrap();
    let v: Value = serde_json::from_slice(&bytes).unwrap();
    assert!(v["model"]["classes"]["urn:t:Unused"].is_array(), "{v}");
    let (code, out) = dir.check(ONTOLOGY, &QUERY, &bytes);
    assert_eq!((code, &out["proof"]), (Some(0), &json!("not_subsumed")));

    // No proof, no file.
    std::fs::remove_file(&file).unwrap();
    let (code, ..) = dir.run(ONTOLOGY, &["urn:t:A", "urn:t:B"], &write);
    assert_eq!(code, Some(3));
    assert!(!std::path::Path::new(&file).exists());
}

/// F1 of #885: the shared RDF/XML reader accepts this prefix of a file.
#[test]
fn partly_read_ontology_is_never_valid() {
    let dir = Dir::new("partial");
    let onto = r#"<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:owl="http://www.w3.org/2002/07/owl#"><owl:Class rdf:about="urn:A"/>"#;
    let c = json!({
        "format": "rustdl-finite-model",
        "version": 1,
        "ontology_sha256": "7ff247329b58047a649e0ff77eb80d28b2ac69999039d2af7219b13decd9278b",
        "query": ["urn:A"],
        "model": {"size": 1, "classes": {"urn:A": [0]}, "properties": {}, "individuals": {}}
    });
    let (code, out) = dir.check(onto, &["urn:A"], c.to_string().as_bytes());
    assert_eq!((code, &out["outcome"]), (Some(3), &json!("unsupported")));
}

#[test]
fn arguments_and_io() {
    let dir = Dir::new("arguments");
    let file = dir.put("c.json", b"{}");
    for more in [
        &["--max-size", "1"][..],
        &["--timeout-ms", "1"],
        &["--write-certificate", "x"],
    ] {
        let options = [&["--check-certificate", &file][..], more].concat();
        assert_eq!(dir.run("Ontology()", &[], &options).0, Some(2), "{more:?}");
    }
    let absent = dir.0.join("no-such-directory/c.json");
    let absent = absent.to_str().unwrap();
    let write = [&SEARCH[..], &["--write-certificate", absent]].concat();
    for (options, verb) in [
        (&["--check-certificate", absent][..], "reading"),
        (&write[..], "writing"),
    ] {
        let (code, out, err) = dir.run("Ontology()", &[], options);
        assert_eq!((code, out.as_str()), (Some(1), ""));
        assert_eq!(
            err.lines().next(),
            Some(format!("Error: {verb} {absent}").as_str())
        );
    }
    let (code, out, _) = dir.run("Ontology()", &[], &["--check-certificate", &file]);
    assert_eq!(code, Some(3));
    assert_eq!(
        out,
        "invalid certificate: malformed: missing field `format` at line 1 column 2. This proves nothing about the query.\n"
    );
}
