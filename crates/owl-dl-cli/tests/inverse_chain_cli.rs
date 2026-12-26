//! #883: exercise default classify, including its trusted wedge answers.
#![allow(clippy::unwrap_used)]

use std::process::Command;

const TWO: &str = "InverseObjectProperties(:r :p)
InverseObjectProperties(:t :r)";

fn json(cmd: &str, axioms: &str) -> serde_json::Value {
    let path = std::env::current_exe().unwrap().with_file_name(format!(
        "inverse-chain-{}-{:?}.ofn",
        std::process::id(),
        std::thread::current().id()
    ));
    std::fs::write(
        &path,
        format!("Prefix(:=<http://ex/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<http://ex/o>\n{axioms}\n)"),
    )
    .unwrap();
    let mut cli = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    for (key, _) in std::env::vars() {
        if key.starts_with("RUSTDL_") {
            cli.env_remove(key);
        }
    }
    // Verdicts only: no clock may cut a probe on a busy machine.
    if cmd == "classify" {
        cli.env("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "60000")
            .args([cmd, "--json", "--pair-timeout-ms", "0"]);
    } else {
        cli.args([cmd, "--json"]);
    }
    let out = cli.arg(&path).output().unwrap();
    std::fs::remove_file(path).unwrap();
    serde_json::from_slice(&out.stdout)
        .unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out.stderr)))
}

#[test]
fn reflexive_inverse_chains() {
    for (path, expected) in [
        (TWO, true),
        (
            "InverseObjectProperties(:r :p) InverseObjectProperties(:s :r)
          EquivalentObjectProperties(:s :u) SubObjectPropertyOf(:u :v)
          InverseObjectProperties(:t :v)",
            true,
        ),
        (
            "InverseObjectProperties(:r :p) InverseObjectProperties(:s :r)
          SubObjectPropertyOf(:s :u) InverseObjectProperties(:v :u)
          EquivalentObjectProperties(:v :w) InverseObjectProperties(:t :w)",
            true,
        ),
        // The same step against the order of the equivalence.
        (
            "InverseObjectProperties(:r :p) InverseObjectProperties(:s :r)
          EquivalentObjectProperties(:u :s) InverseObjectProperties(:t :u)",
            true,
        ),
        // A super-role's loops need not belong to its sub-role.
        (
            "InverseObjectProperties(:r :p) InverseObjectProperties(:s :r)
          EquivalentObjectProperties(:s :u) SubObjectPropertyOf(:v :u)
          InverseObjectProperties(:t :v)",
            false,
        ),
        (
            "InverseObjectProperties(:r :p) InverseObjectProperties(:t :s)",
            false,
        ),
    ] {
        let v = json(
            "classify",
            &format!(
                "{path}
            ReflexiveObjectProperty(:p)
            SubClassOf(ObjectSomeValuesFrom(:t :E) :F)
            DisjointClasses(:E :F)
            SubClassOf(:X :E)"
            ),
        );
        assert_eq!(v["consistent"], true, "{path}: {v}");
        let mut empty: Vec<_> = v["unsatisfiable"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x.as_str().unwrap())
            .collect();
        empty.sort_unstable();
        let wanted: &[&str] = if expected {
            &["http://ex/E", "http://ex/X"]
        } else {
            &[]
        };
        assert_eq!(empty, wanted, "{path}: {v}");
    }
}

#[test]
fn reflexive_inverse_chain_inconsistency() {
    let axioms = format!(
        "{TWO}
        DisjointClasses(:F :E)
        SubClassOf(:A ObjectSomeValuesFrom(:w :B))
        SubClassOf(:D ObjectSomeValuesFrom(:v :A))
        SubClassOf(:B ObjectSomeValuesFrom(:v :E))
        SubClassOf(ObjectSomeValuesFrom(:t :E) :F)
        ReflexiveObjectProperty(:p)
        ObjectPropertyDomain(:r :D)"
    );
    for cmd in ["classify", "consistent"] {
        assert_eq!(json(cmd, &axioms)["consistent"], false, "{cmd}");
    }
}

#[test]
fn two_inverses_preserve_role_constraints() {
    for probe in [
        "SymmetricObjectProperty(:p)
         SubClassOf(:X ObjectSomeValuesFrom(:t ObjectAllValuesFrom(:t ObjectComplementOf(:X))))",
        "TransitiveObjectProperty(:p)
         SubClassOf(:X ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:t :E)))
         SubClassOf(:X ObjectAllValuesFrom(:t ObjectComplementOf(:E)))",
        "FunctionalObjectProperty(:p)
         SubClassOf(:X ObjectSomeValuesFrom(:t :E))
         SubClassOf(:X ObjectSomeValuesFrom(:t ObjectComplementOf(:E)))",
        "IrreflexiveObjectProperty(:p) SubClassOf(:X ObjectHasSelf(:t))",
        "AsymmetricObjectProperty(:p) SubClassOf(:X ObjectHasSelf(:t))",
        "DisjointObjectProperties(:p :u)
         SubClassOf(:X ObjectHasSelf(:t)) SubClassOf(:X ObjectHasSelf(:u))",
        "SubObjectPropertyOf(:p :u) SubClassOf(:X ObjectSomeValuesFrom(:t :E))
         SubClassOf(:X ObjectAllValuesFrom(:u ObjectComplementOf(:E)))",
    ] {
        let v = json("classify", &format!("{TWO}\n{probe}"));
        assert_eq!(
            v["unsatisfiable"],
            serde_json::json!(["http://ex/X"]),
            "{probe}: {v}"
        );
    }
}

/// Each D has a t loop, and q⁻ is functional, so its only q-predecessor is
/// itself. Every B has a t-successor in D, so every B is such a D. An E with a
/// q-successor in B is therefore that successor, and cannot have two.
#[test]
fn functional_return_through_an_inverse_chain() {
    for (domain, expected) in [
        (
            "SubClassOf(:D ObjectHasSelf(:p))",
            serde_json::json!(["http://ex/E"]),
        ),
        ("SubClassOf(:D owl:Thing)", serde_json::json!([])),
    ] {
        let v = json(
            "classify",
            &format!(
                "InverseObjectProperties(:r :p) InverseObjectProperties(:r :s)
                 InverseObjectProperties(:s :t) SubObjectPropertyOf(:t :q)
                 FunctionalObjectProperty(ObjectInverseOf(:q))
                 SubClassOf(:B ObjectSomeValuesFrom(:t :D))
                 SubClassOf(:E ObjectMinCardinality(2 :q :B))
                 {domain}"
            ),
        );
        assert_eq!(v["unsatisfiable"], expected, "{domain}: {v}");
    }
}
