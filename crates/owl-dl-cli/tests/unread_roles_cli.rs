//! `RUSTDL_UNREAD_ROLES`, on by default, on the command line: what `classify` reports, `=0` as the
//! way back, and the commands and options that must keep every axiom, since they read more than
//! `classify` does.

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

/// The limits that are short by default, so that an answer does not depend on the load of the
/// machine. What a test sets itself comes after these.
const AMPLE: [(&str, &str); 7] = [
    ("RUSTDL_CLASSIFY_INCONSISTENCY_MS", "600000"),
    ("RUSTDL_CLASSIFY_CONSISTENCY_PROBE_MS", "600000"),
    ("RUSTDL_CLASSIFY_DERIVED_SAME_MS", "600000"),
    ("RUSTDL_CONSISTENCY_DATA_COUNTING_VERIFY_MS", "600000"),
    ("RUSTDL_LABEL_CACHE_TIMEOUT_MS", "600000"),
    ("RUSTDL_WEDGE_BLOCK_VERIFY_MS", "600000"),
    ("RUSTDL_WEDGE_RECHECK_MS", "600000"),
];

/// As shipped (`on`), but for the minimum, or with `RUSTDL_UNREAD_ROLES=0`.
fn command(on: bool, env: &[(&str, &str)], args: &[&str]) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    cmd.args(args);
    if args[0] == "classify" {
        // The default of 5 ms is short too.
        cmd.args(["--pair-timeout-ms", "0"]);
    }
    cmd.env_remove("RUSTDL_SHARED_MODEL")
        .env_remove("RUSTDL_UNREAD_ROLES")
        .env("RUSTDL_UNREAD_ROLES_MIN", "1")
        .envs(AMPLE)
        .envs(env.iter().copied());
    if !on {
        cmd.env("RUSTDL_UNREAD_ROLES", "0");
    }
    cmd
}

fn run(on: bool, env: &[(&str, &str)], args: &[&str]) -> Output {
    command(on, env, args).output().unwrap()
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

const OPEN: &str = "SubClassOf(:A ObjectSomeValuesFrom(:r :B)) SubClassOf(:B :C)";

#[test]
fn classify_reports_what_was_left_out() {
    let path = write("open", OPEN);
    let file = path.to_str().unwrap();
    let off = json(false, &[], &["classify", "--json", file]);
    assert!(off.get("unread_existentials").is_none());

    let on = json(true, &[], &["classify", "--json", file]);
    let what = &on["unread_existentials"];
    assert_eq!(
        (&what["left_out"], &what["full_run"]),
        (&1.into(), &false.into())
    );
    assert!(what["not_used"].is_null());
    assert_eq!(on["completeness_guaranteed"], true);
    assert_eq!(on["direct_subsumptions"], off["direct_subsumptions"]);

    let text = run(true, &[], &["classify", file]);
    let out = String::from_utf8(text.stdout).unwrap();
    assert!(
        out.contains("# unread existentials: left_out=1 put_back=0 full_run=false"),
        "{out}"
    );
    let _ = std::fs::remove_file(path);
}

/// The counts that the process keeps are those of the last run alone: on the whole ontology, or with
/// one of two axioms put back.
#[test]
fn a_second_run_reports_its_own_counts() {
    // What goes has an inverse, so the whole ontology needs the wedge.
    let empty = "SubClassOf(:A ObjectSomeValuesFrom(ObjectInverseOf(:r) :B)) \
         SubClassOf(:B owl:Nothing) SubClassOf(:Y :A) \
         SubClassOf(:P ObjectSomeValuesFrom(:s :P)) \
         SubClassOf(:P ObjectAllValuesFrom(ObjectInverseOf(:s) :T))";
    let other = "SubClassOf(:N ObjectSomeValuesFrom(ObjectInverseOf(:q) :C))";
    let path = write("full", &format!("{empty} {other}"));
    let file = path.to_str().unwrap();
    let rest = write(
        "rest-of-two",
        &format!("{empty} Declaration(Class(:N)) Declaration(Class(:C))"),
    );
    let rest_file = rest.to_str().unwrap();
    // One context is not enough for the inverse role, so every saturation is cut.
    for env in [
        vec![("RUSTDL_SAT_INVERSE", "0")],
        vec![("RUSTDL_SAT_INVERSE", "1"), ("RUSTDL_SAT_INVERSE_MAX", "1")],
    ] {
        let compare = |least: &str, same_as: &str, left_out: u64, put_back: u64, full_run: bool| {
            let off = json(false, &env, &["classify", "--json", same_as]);
            let on_env = [&env[..], &[("RUSTDL_UNREAD_ROLES_MIN", least)]].concat();
            let mut on = json(true, &on_env, &["classify", "--json", file]);
            let what = on
                .as_object_mut()
                .unwrap()
                .remove("unread_existentials")
                .unwrap();
            assert_eq!(what["left_out"], left_out);
            assert_eq!(what["put_back"], put_back);
            assert_eq!(what["full_run"], full_run);
            assert_eq!(what["full_run_reason"].is_string(), full_run);
            let wall = |v: &mut serde_json::Value| v["shared_model"]["wall_ms"] = 0.into();
            let mut off = off;
            wall(&mut on);
            wall(&mut off);
            assert_eq!(on, off);
            off
        };
        let off = compare("1", rest_file, 1, 1, false);
        assert_eq!(
            off.get("saturation_inverse_cuts").is_some(),
            env.len() == 2,
            "{off}"
        );
        compare("2", file, 2, 0, true);
    }
    let _ = std::fs::remove_file(rest);
    let _ = std::fs::remove_file(path);
}

#[test]
fn the_other_commands_keep_all_axioms() {
    let path = write("rest", &format!("{OPEN} ClassAssertion(:A :a)"));
    let file = path.to_str().unwrap();
    let commands: &[&[&str]] = &[
        &["classify", "--json", "--saturation-only", file],
        &["classify", "--json", "--n2-classify", file],
        &["realize", "--json", file],
        &["consistent", "--json", file],
        &["subclass-expr", "--json", file, ":A", ":r some :B"],
        &["instances-expr", "--json", file, ":r some :B"],
        &["sat-expr", "--json", file, ":A and (:r only owl:Nothing)"],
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
        assert_eq!(off.stderr, on.stderr, "{args:?}");
        let (off, on) = (
            String::from_utf8(off.stdout).unwrap(),
            String::from_utf8(on.stdout).unwrap(),
        );
        assert_eq!(off, on, "{args:?}");
        assert!(!on.contains("unread"), "{args:?}");
    }
    // A session reads its ontology from standard input.
    let request = serde_json::json!({"op": "init", "functional_syntax": std::fs::read_to_string(&path).unwrap()});
    let input = path.with_extension("jsonl");
    std::fs::write(&input, format!("{request}\n")).unwrap();
    let session = |on| {
        let out = command(on, &[], &["incremental", "--jsonl"])
            .stdin(std::fs::File::open(&input).unwrap())
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()
    };
    let (off, on) = (session(false), session(true));
    assert_eq!(off["status"], "ok", "{off}");
    assert_eq!(off["rows"], on["rows"]);
    assert_eq!(
        off["completeness_guaranteed"],
        on["completeness_guaranteed"]
    );
    assert!(!on.to_string().contains("unread"), "{on}");
    let _ = std::fs::remove_file(input);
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
