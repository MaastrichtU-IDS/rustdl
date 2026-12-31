//! The hidden diagnostic `shared-model`: what it prints, and its exit codes.

use std::process::Command;

fn run(name: &str, axioms: &str, args: &[&str]) -> (Option<i32>, String) {
    let file = std::env::temp_dir().join(format!("shared-model-{}-{name}.ofn", std::process::id()));
    let text = format!(
        "Prefix(:=<urn:t#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<urn:t>\n{axioms}\n)"
    );
    std::fs::write(&file, text).expect("write the fixture");
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg("shared-model")
        // The saturation would prove the clashes with it.
        .env("RUSTDL_SAT_INVERSE", "0")
        .args(args)
        .arg(&file)
        .output()
        .expect("run rustdl");
    let _ = std::fs::remove_file(&file);
    let stdout = String::from_utf8(out.stdout).expect("UTF-8");
    (out.status.code(), stdout)
}

#[test]
fn lists_what_is_certified_and_what_stays_open() {
    let axioms = "SubClassOf(:A :B) SubClassOf(:X ObjectIntersectionOf(:Y :Z)) \
                  DisjointClasses(:Y :Z)";
    let (code, out) = run("list", axioms, &["--list"]);
    assert_eq!(code, Some(0), "{out}");
    assert!(out.contains("# certified satisfiable: 4\n"), "{out}");
    assert!(out.contains("\nurn:t#A certified\n"), "{out}");
    assert!(out.contains("\nurn:t#X unsatisfiable\n"), "{out}");
    let (_, out) = run("supers", axioms, &["--list", "--supers"]);
    assert!(
        out.contains("\nurn:t#A certified urn:t#A urn:t#B\n"),
        "{out}"
    );
}

#[test]
fn names_the_reason_when_nothing_is_certified() {
    let (code, out) = run("refused", "SubClassOf(:A ObjectHasValue(:r :i))", &[]);
    assert_eq!(code, Some(3));
    assert_eq!(
        out,
        "# nothing certified: refused: unsupported: ObjectHasValue\n"
    );
    let (code, out) = run("bound", "SubClassOf(:A :B)", &["--max-contexts", "1"]);
    assert_eq!(code, Some(3));
    assert!(out.contains("the bound on contexts was reached"), "{out}");
}

#[test]
fn proves_a_clash_from_the_axioms_behind_it() {
    let axioms = "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) DisjointClasses(:A :C) \
                  SubClassOf(:B ObjectAllValuesFrom(ObjectInverseOf(:r) :C)) SubClassOf(:B :D)";
    for batch in ["0", "1"] {
        let (code, out) = run("prove", axioms, &["--prove", "--batch", batch]);
        assert_eq!(code, Some(0), "{out}");
        let proved = "# proved unsatisfiable: 1 of 1 clashing, by 3 of ";
        assert!(out.contains(proved), "{out}");
        assert!(out.contains("\nurn:t#A unsatisfiable (proved)\n"), "{out}");
    }
}

#[test]
fn stays_out_of_the_help_text() {
    let help = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg("--help")
        .output()
        .expect("run rustdl");
    let help = String::from_utf8(help.stdout).expect("UTF-8");
    assert!(help.contains("classify") && !help.contains("shared-model"));
}
