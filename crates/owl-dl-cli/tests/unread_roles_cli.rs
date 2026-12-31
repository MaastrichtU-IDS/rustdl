//! `RUSTDL_UNREAD_ROLES=1` on the command line: what `classify` reports, and the commands and
//! options that must keep every axiom, since they read more than `classify` does.

#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

fn write(name: &str, body: &str) -> PathBuf {
    let path =
        std::env::temp_dir().join(format!("rustdl-unread-{}-{name}.ofn", std::process::id()));
    let src = format!(
        "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://t/x>\n{body}\n)\n"
    );
    std::fs::write(&path, src).unwrap();
    path
}

fn run(on: bool, env: &[(&str, &str)], args: &[&str]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    cmd.args(args)
        .env_remove("RUSTDL_SHARED_MODEL")
        .env_remove("RUSTDL_UNREAD_ROLES")
        .env("RUSTDL_UNREAD_ROLES_MIN", "1")
        .envs(env.iter().copied());
    if on {
        cmd.env("RUSTDL_UNREAD_ROLES", "1");
    }
    cmd.output().unwrap()
}

fn json(on: bool, env: &[(&str, &str)], args: &[&str]) -> serde_json::Value {
    let out = run(on, env, args);
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

/// The union keeps it off the pure-EL path.
const OPEN: &str =
    "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:N ObjectUnionOf(:N1 :N2))";

#[test]
fn classify_reports_what_was_left_out() {
    let path = write("open", OPEN);
    let file = path.to_str().unwrap();
    let off = json(false, &[], &["classify", "--json", file]);
    assert!(
        off.get("unread_existentials").is_none() && off.get("unread_fillers_undecided").is_none()
    );

    let on = json(true, &[], &["classify", "--json", file]);
    let what = &on["unread_existentials"];
    assert_eq!(
        (&what["left_out"], &what["full_run"]),
        (&1.into(), &false.into())
    );
    assert!(what["not_used"].is_null());
    assert_eq!(on["unread_fillers_undecided"], 1);
    assert_eq!(
        (&on["completeness_guaranteed"], &on["incomplete"]),
        (&false.into(), &false.into())
    );
    assert_eq!(on["direct_subsumptions"], off["direct_subsumptions"]);

    let text = run(true, &[], &["classify", file]);
    let (out, err) = (
        String::from_utf8(text.stdout).unwrap(),
        String::from_utf8(text.stderr).unwrap(),
    );
    assert!(
        out.contains("# unread existentials: left_out=1 fillers_undecided=1 full_run=false"),
        "{out}"
    );
    assert!(
        err.contains("NOT GUARANTEED COMPLETE: RUSTDL_UNREAD_ROLES=1 left out 1 axiom(s)"),
        "{err}"
    );

    let model = json(
        true,
        &[("RUSTDL_SHARED_MODEL", "1")],
        &["classify", "--json", file],
    );
    assert_eq!(model["unread_fillers_undecided"], 0);
    let _ = std::fs::remove_file(path);
}

/// The counts that the process keeps are those of the second run alone.
#[test]
fn a_full_run_reports_its_own_counts() {
    let path = write(
        "full",
        &format!("{OPEN} SubClassOf(:B owl:Nothing) SubClassOf(:Y ObjectUnionOf(:A :Z))"),
    );
    let file = path.to_str().unwrap();
    // One context is not enough for the inverse role, so every saturation is cut.
    for env in [
        vec![],
        vec![("RUSTDL_SAT_INVERSE", "1"), ("RUSTDL_SAT_INVERSE_MAX", "1")],
    ] {
        let off = json(false, &env, &["classify", "--json", file]);
        let mut on = json(true, &env, &["classify", "--json", file]);
        let what = on
            .as_object_mut()
            .unwrap()
            .remove("unread_existentials")
            .unwrap();
        assert_eq!(
            (&what["left_out"], &what["full_run"]),
            (&1.into(), &true.into())
        );
        assert_eq!(
            on.as_object_mut()
                .unwrap()
                .remove("unread_fillers_undecided")
                .unwrap(),
            0
        );
        assert_eq!(on, off);
        assert!(
            off["wedge_block_validation"]["sat_exits"].as_u64().unwrap() > 0,
            "{off}"
        );
    }
    let _ = std::fs::remove_file(path);
}

#[test]
fn the_other_commands_keep_all_axioms() {
    let path = write("rest", &format!("{OPEN} ClassAssertion(:A :a)"));
    let file = path.to_str().unwrap();
    let commands: &[&[&str]] = &[
        &["classify", "--json", "--saturation-only", file],
        &["classify", "--json", "--n2-classify", "--pair-timeout-ms", "20000", file],
        &["realize", "--json", file],
        &["consistent", "--json", file],
        &[
            "subclass-expr",
            "--json",
            file,
            ":A",
            "ObjectSomeValuesFrom(:r :B)",
        ],
        &[
            "instances-expr",
            "--json",
            file,
            "ObjectSomeValuesFrom(:r :B)",
        ],
        &[
            "sat-expr",
            "--json",
            file,
            "ObjectIntersectionOf(:A ObjectAllValuesFrom(:r owl:Nothing))",
        ],
        &["subclass", file, "http://t/A", "http://t/B"],
        &["verify-el", "--json", file],
    ];
    for args in commands {
        let (off, on) = (run(false, &[], args), run(true, &[], args));
        assert!(
            !off.stdout.is_empty(),
            "{args:?}: {}",
            String::from_utf8_lossy(&off.stderr)
        );
        assert_eq!(off.status, on.status, "{args:?}");
        let (off, on) = (
            String::from_utf8(off.stdout).unwrap(),
            String::from_utf8(on.stdout).unwrap(),
        );
        assert_eq!(off, on, "{args:?}");
        assert!(!on.contains("unread"), "{args:?}");
    }
    // These two answers need the axiom that `classify` leaves out.
    let sub = json(true, &[], commands[4]);
    assert_eq!(sub["entailed"], true);
    let of = json(true, &[], commands[5]);
    assert_eq!(of["instances"].as_array().unwrap().len(), 1);
    let _ = std::fs::remove_file(path);
}

#[test]
fn a_global_limit_switches_it_off() {
    let path = write("limit", OPEN);
    let on = json(
        true,
        &[],
        &[
            "classify",
            "--json",
            "--global-timeout-ms",
            "60000",
            path.to_str().unwrap(),
        ],
    );
    assert_eq!(on["unread_existentials"]["left_out"], 0);
    assert_eq!(
        on["unread_existentials"]["not_used"],
        "a global time limit is set"
    );
    let _ = std::fs::remove_file(path);
}
