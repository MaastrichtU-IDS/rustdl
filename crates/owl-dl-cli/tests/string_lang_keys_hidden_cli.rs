//! #722 (stage 2a) review condition 2: a string-language key's IRI carries its whole spec
//! (`urn:rustdl-dkey:str:~<hex>`), which is long and opaque. No CLI surface may print it;
//! where a key has to be shown (a proof's derived axiom), it shows its restriction instead
//! (`urn:rustdl-dkey:str:xsd:string[pattern "…"]`). A control checks that the proof really
//! cites a language key, so a clean grep proves something.
#![allow(clippy::unwrap_used)]

use std::process::Command;

const ONTO: &str = r#"Prefix(:=<http://e#>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)
Ontology(<http://e/lang>
Declaration(Class(:B)) Declaration(Class(:C)) Declaration(Class(:A))
Declaration(DataProperty(:p)) Declaration(NamedIndividual(:x)) Declaration(Datatype(:d))
DatatypeDefinition(:d DatatypeRestriction(xsd:string xsd:pattern "[a-z0-9]+"))
EquivalentClasses(:B DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+[0-9]")))
EquivalentClasses(:C DataSomeValuesFrom(:p :d))
SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")))
SubClassOf(:A DataAllValuesFrom(:p DatatypeRestriction(xsd:string xsd:pattern "[0-9]+")))
ClassAssertion(:B :x)
)
"#;

fn run(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .env_remove("RUSTDL_HOME")
        .env_remove("RUSTDL_ORE_DIR")
        .args(args)
        .output()
        .unwrap();
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[test]
fn no_surface_prints_a_language_key_spec() {
    let dir = std::path::PathBuf::from(env!("CARGO_TARGET_TMPDIR"));
    let f = dir.join("string_lang_keys_hidden.ofn");
    std::fs::write(&f, ONTO).unwrap();
    let f = f.to_str().unwrap();
    let (b, c, a) = ("http://e#B", "http://e#C", "http://e#A");
    // Control: the subsumption is found, and its proof cites a language key by display.
    // The IRI is percent-encoded in the rendered axiom.
    let proof = run(&["prove", "--json", f, b, c])
        .replace("%5B", "[")
        .replace("%5D", "]")
        .replace("%20", " ")
        .replace("%22", "\\\"");
    assert!(
        proof.contains(r#"str:xsd:string[pattern \"[a-z]+[0-9]\"]"#),
        "the proof shows the key's restriction:\n{proof}"
    );
    for args in [
        vec!["classify", "--json", f],
        vec!["classify", f],
        vec!["realize", "--json", f],
        vec!["consistent", "--json", f],
        vec!["disjoint", "--json", f],
        vec!["individuals", "--json", f],
        vec!["property-values", "--json", f],
        vec!["explain", f, b, c],
        vec!["subclass", f, b, c],
        vec!["sat", f, a],
        vec!["instances", f, c],
        vec!["prove", "--json", f, b, c],
        vec!["prove", f, b, c],
        vec!["justify", f, b, c],
        vec!["diagnose", f],
        vec!["repair", f, a],
    ] {
        let out = run(&args);
        assert!(
            !out.contains("str:~"),
            "`{}` prints a language key's spec:\n{out}",
            args.join(" ")
        );
    }
}
