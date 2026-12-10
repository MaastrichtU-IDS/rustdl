//! #699: a deeply nested class expression or data range is answered up to the nesting limit
//! (`RUSTDL_MAX_NESTING`, default 30,000) and refused with a clean error beyond it, on every
//! surface and on a small main stack. It used to abort (`fatal runtime error: stack overflow`,
//! exit 134) at about 500 levels on a 1 MiB stack and about 4,500 on an 8 MiB one, in the
//! readers, in conversion or in a later pass (after #706's sized thread: about 32,000).
//!
//! Every fixture makes `A` unsatisfiable whenever it is read, and is exactly `depth` deep as
//! `owl_dl_core::nesting::component_depth` counts:
//! - `some`: `A ⊑ ∃r.∃r.…∃r.B`, `B ⊑ ⊥`, in OWL/XML, nested RDF/XML and flat RDF/XML (a chain
//!   of `rdf:nodeID` blank nodes: element depth 2, so no text scan can bound it);
//! - `mixed`: the same chain built from `¬∀r.¬X`, `∃r.(B ⊔ X)`, `∃r.(C ⊓ X)` and `∃r.X`, each
//!   equivalent to `∃r.X` given `B ⊑ ⊥`;
//! - `data`: `A ⊑ ∃d.¬¬…¬xsd:integer` with an odd number of complements and `d`'s range
//!   `xsd:integer`.
//!
//! The 1 MiB runs emulate the Windows main thread with `ulimit -s 1024` on Unix; on Windows
//! they run on the real one.
//!
//! horned-owl's RDF/XML reader takes time quadratic in the nesting (about 4 CPU-s at 5,000
//! levels in release, 30 in debug, 88 at 20,000, over 300 at 50,000), so the RDF/XML fixtures
//! run `sat` only, at [`RDF_DEPTH`] and, under `RUSTDL_MAX_NESTING` = [`RDF_DEPTH`], one past it;
//! the other commands and the far-past depths use OWL/XML.
#![allow(clippy::unwrap_used)]

use std::path::PathBuf;
use std::process::{Command, Output};

const X: &str = "http://ex/#";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
const LIMIT: usize = 30_000;
/// The RDF/XML fixtures' depth, below [`LIMIT`] (the reader is quadratic).
const RDF_DEPTH: usize = 5_000;

/// A per-test fixture file, removed on drop.
struct Fixture(PathBuf);

impl Fixture {
    fn new(name: &str, src: &str) -> Self {
        let path = std::env::temp_dir().join(format!("rustdl-deep-{}-{name}", std::process::id()));
        std::fs::write(&path, src).unwrap();
        Self(path)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// `open` × n, then `leaf`, then `close` × n, without quadratic copying.
fn nest(steps: &[(&str, &str)], leaf: &str) -> String {
    let mut s = String::new();
    for (open, _) in steps {
        s.push_str(open);
    }
    s.push_str(leaf);
    for (_, close) in steps.iter().rev() {
        s.push_str(close);
    }
    s
}

fn owx_doc(axioms: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<Ontology xmlns="http://www.w3.org/2002/07/owl#" ontologyIRI="http://ex/o">
<Declaration><Class IRI="{X}A"/></Declaration>
<Declaration><Class IRI="{X}B"/></Declaration>
<Declaration><Class IRI="{X}C"/></Declaration>
<Declaration><ObjectProperty IRI="{X}r"/></Declaration>
<Declaration><DataProperty IRI="{X}d"/></Declaration>
<SubClassOf><Class IRI="{X}B"/><Class IRI="{NOTHING}"/></SubClassOf>
{axioms}
</Ontology>
"#
    )
}

fn owx_some(depth: usize) -> String {
    let open = format!(r#"<ObjectSomeValuesFrom><ObjectProperty IRI="{X}r"/>"#);
    let steps = vec![(open.as_str(), "</ObjectSomeValuesFrom>"); depth];
    let ce = nest(&steps, &format!(r#"<Class IRI="{X}B"/>"#));
    owx_doc(&format!(
        r#"<SubClassOf><Class IRI="{X}A"/>{ce}</SubClassOf>"#
    ))
}

fn owx_mixed(depth: usize) -> String {
    let r = format!(r#"<ObjectProperty IRI="{X}r"/>"#);
    let neg_all_neg = (
        format!("<ObjectComplementOf><ObjectAllValuesFrom>{r}<ObjectComplementOf>"),
        "</ObjectComplementOf></ObjectAllValuesFrom></ObjectComplementOf>".to_string(),
        3,
    );
    let some_union = (
        format!(r#"<ObjectSomeValuesFrom>{r}<ObjectUnionOf><Class IRI="{X}B"/>"#),
        "</ObjectUnionOf></ObjectSomeValuesFrom>".to_string(),
        2,
    );
    let some_and = (
        format!(r#"<ObjectSomeValuesFrom>{r}<ObjectIntersectionOf><Class IRI="{X}C"/>"#),
        "</ObjectIntersectionOf></ObjectSomeValuesFrom>".to_string(),
        2,
    );
    let some = (
        format!("<ObjectSomeValuesFrom>{r}"),
        "</ObjectSomeValuesFrom>".to_string(),
        1,
    );
    let cycle = [&neg_all_neg, &some_union, &some_and, &some];
    let (mut steps, mut left, mut i) = (Vec::new(), depth, 0);
    while left > 0 {
        let step = if cycle[i % 4].2 <= left {
            cycle[i % 4]
        } else {
            &some
        };
        steps.push((step.0.as_str(), step.1.as_str()));
        left -= step.2;
        i += 1;
    }
    let ce = nest(&steps, &format!(r#"<Class IRI="{X}B"/>"#));
    owx_doc(&format!(
        r#"<SubClassOf><Class IRI="{X}A"/>{ce}</SubClassOf>"#
    ))
}

/// `depth` must be even: `∃d` plus an odd number of complements.
fn owx_data(depth: usize) -> String {
    let xsd_int = "http://www.w3.org/2001/XMLSchema#integer";
    let steps = vec![("<DataComplementOf>", "</DataComplementOf>"); depth - 1];
    let dr = nest(&steps, &format!(r#"<Datatype IRI="{xsd_int}"/>"#));
    owx_doc(&format!(
        r#"<DataPropertyRange><DataProperty IRI="{X}d"/><Datatype IRI="{xsd_int}"/></DataPropertyRange>
<SubClassOf><Class IRI="{X}A"/><DataSomeValuesFrom><DataProperty IRI="{X}d"/>{dr}</DataSomeValuesFrom></SubClassOf>"#
    ))
}

fn rdf_doc(body: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#" xmlns:rdfs="http://www.w3.org/2000/01/rdf-schema#" xmlns:owl="http://www.w3.org/2002/07/owl#">
<owl:Ontology rdf:about="http://ex/o"/>
<owl:ObjectProperty rdf:about="{X}r"/>
<owl:Class rdf:about="{X}B"><rdfs:subClassOf rdf:resource="{NOTHING}"/></owl:Class>
{body}
</rdf:RDF>
"#
    )
}

fn rdf_some(depth: usize) -> String {
    let open =
        format!(r#"<owl:Restriction><owl:onProperty rdf:resource="{X}r"/><owl:someValuesFrom>"#);
    let steps = vec![(open.as_str(), "</owl:someValuesFrom></owl:Restriction>"); depth];
    let ce = nest(&steps, &format!(r#"<owl:Class rdf:about="{X}B"/>"#));
    rdf_doc(&format!(
        r#"<owl:Class rdf:about="{X}A"><rdfs:subClassOf>{ce}</rdfs:subClassOf></owl:Class>"#
    ))
}

fn rdf_flat(depth: usize) -> String {
    use std::fmt::Write;
    let mut body =
        format!(r#"<owl:Class rdf:about="{X}A"><rdfs:subClassOf rdf:nodeID="b0"/></owl:Class>"#);
    for i in 0..depth {
        let filler = if i + 1 < depth {
            format!(r#"rdf:nodeID="b{}""#, i + 1)
        } else {
            format!(r#"rdf:resource="{X}B""#)
        };
        write!(
            body,
            "\n<owl:Restriction rdf:nodeID=\"b{i}\"><owl:onProperty rdf:resource=\"{X}r\"/>\
             <owl:someValuesFrom {filler}/></owl:Restriction>"
        )
        .unwrap();
    }
    rdf_doc(&body)
}

/// Every fixture shape, by name and file extension.
/// A fixture shape: its name, its file extension and its generator.
type Shape = (&'static str, &'static str, fn(usize) -> String);

fn shapes() -> Vec<Shape> {
    vec![
        ("some", "owx", owx_some),
        ("some", "rdf", rdf_some),
        ("flat", "rdf", rdf_flat),
        ("mixed", "owx", owx_mixed),
        ("data", "owx", owx_data),
    ]
}

/// Runs `rustdl ARGS…` with no inherited `RUSTDL_*` and `env` added. On Unix the main
/// stack is limited to `stack_kib` (`ulimit -s`); on Windows the binary runs directly, on the
/// platform's own 1 MiB main thread, which is what the 1 MiB runs emulate elsewhere.
fn rustdl(stack_kib: usize, env: &[(&str, &str)], args: &[&str]) -> Output {
    let bin = env!("CARGO_BIN_EXE_rustdl");
    let mut cmd = if cfg!(unix) {
        let mut c = Command::new("sh");
        c.arg("-c")
            .arg(format!("ulimit -s {stack_kib} && exec \"$0\" \"$@\""))
            .arg(bin);
        c
    } else {
        Command::new(bin)
    };
    for (k, _) in std::env::vars() {
        if k.starts_with("RUSTDL_") {
            cmd.env_remove(k);
        }
    }
    cmd.envs(env.iter().copied()).args(args).output().unwrap()
}

fn text(o: &Output) -> (String, String) {
    (
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// Asserts `o` exited 0 and returns its stdout.
fn ok(what: &str, o: &Output) -> String {
    let (out, err) = text(o);
    assert!(o.status.success(), "{what}: {:?}\n{err}", o.status);
    out
}

/// Asserts `o` is the clean too-deep error for `depth` (exit 1, not a signal).
fn too_deep(what: &str, o: &Output, depth: usize, limit: usize) {
    let (_, err) = text(o);
    assert_eq!(o.status.code(), Some(1), "{what}: {:?}\n{err}", o.status);
    let want = format!("nested {depth} levels deep, more than the limit of {limit}");
    assert!(err.contains(&want), "{what}: no `{want}` in\n{err}");
}

/// Conversion keeps only shallow data ranges: the `data` shape's axiom is dropped, and said
/// so, whatever its depth (`A` then reads satisfiable, a signalled miss). What it pins here is
/// that a deep data range is measured and answered without overflowing.
const DATA_DROPPED: &str = "unsupported data range";

/// The lowered limit the full command matrix runs under in a debug build.
const LOW: usize = 2_000;

/// Every shape at `depth` (RDF/XML at most [`RDF_DEPTH`]) under `env`, on a 1 MiB stack:
/// `sat`, and with `all_commands` also `consistent`, `classify` and `explain` (OWL/XML only).
fn every_shape_answers(depth: usize, env: &[(&str, &str)], all_commands: bool) {
    let a = format!("{X}A");
    for (shape, ext, make) in shapes() {
        let depth = if ext == "rdf" {
            depth.min(RDF_DEPTH)
        } else {
            depth
        };
        let f = Fixture::new(&format!("{shape}-{depth}.{ext}"), &make(depth));
        let p = f.0.to_str().unwrap();
        let what = |cmd: &str| format!("{shape}.{ext} at {depth} {cmd}");
        let unsat = shape != "data";
        let run = |cmd: &str, args: &[&str]| {
            let o = rustdl(1024, env, args);
            let out = ok(&what(cmd), &o);
            if !unsat {
                // `classify --json` reports it in the JSON's `dropped`, the others on stderr.
                let (_, err) = text(&o);
                assert!(
                    err.contains(DATA_DROPPED) || out.contains(DATA_DROPPED),
                    "{}: {err}",
                    what(cmd)
                );
            }
            out
        };
        let out = run("sat", &["sat", p, &a]);
        assert_eq!(
            out.trim(),
            if unsat { "unsat" } else { "sat" },
            "{}",
            what("sat")
        );
        if ext == "rdf" || !all_commands {
            continue;
        }
        let out = run("consistent", &["consistent", p]);
        assert_eq!(out.trim(), "consistent", "{}", what("consistent"));
        let out = run("classify", &["classify", "--json", p]);
        let json: serde_json::Value = serde_json::from_str(&out).unwrap();
        let found = json["unsatisfiable"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c == a.as_str());
        if shape == "mixed" && !found {
            // At this depth the tableau's decision-depth cap may cut the one pair that needs
            // it (`depth_capped_pairs`, as on main from about 2,000 levels): sound, flagged.
            assert_eq!(json["incomplete"], true, "{}: {out}", what("classify"));
        } else {
            assert_eq!(found, unsat, "{}: {out}", what("classify"));
        }
        let out = run("explain", &["explain", p, &a, NOTHING]);
        let verdict = if unsat { ": yes" } else { ": no" };
        assert!(out.contains(verdict), "{}: {out}", what("explain"));
    }
}

/// #707's review (F1): with the parse held to the global deadline, `classify` parses on a
/// worker thread, which had a fixed 64 MiB stack; it is sized from the input too.
fn hard_deadline_classify_answers(depth: usize, env: &[(&str, &str)]) {
    let a = format!("{X}A");
    let f = Fixture::new(&format!("hard-{depth}.owx"), &owx_some(depth));
    let p = f.0.to_str().unwrap();
    let mut env = env.to_vec();
    env.push(("RUSTDL_HARD_GLOBAL_DEADLINE", "1"));
    let args = ["classify", "--json", "--global-timeout-ms", "3600000", p];
    let out = ok("classify (hard deadline)", &rustdl(1024, &env, &args));
    let json: serde_json::Value = serde_json::from_str(&out).unwrap();
    let unsat = json["unsatisfiable"].as_array().unwrap();
    assert!(
        unsat.iter().any(|c| c == a.as_str()),
        "hard deadline at {depth}: {out}"
    );
}

/// The commands that also read the parsed ontology itself (justifications, diagnosis,
/// realization, the EL model check), on the plain chain at `depth` under `env`. `prove` runs
/// on a 300-deep chain: its proof grows about as n^2.6 with the chain (12 CPU-s at 1,000
/// levels in release, as on main), which is cost, not stack.
fn the_other_commands_run(depth: usize, env: &[(&str, &str)]) {
    let a = format!("{X}A");
    let f = Fixture::new(&format!("other-{depth}.owx"), &owx_some(depth));
    let p = f.0.to_str().unwrap();
    let short = Fixture::new("other-300.owx", &owx_some(300));
    let q = short.0.to_str().unwrap();
    for args in [
        vec!["subclass", p, &a, NOTHING],
        vec!["justify", p, "subclass", &a, NOTHING],
        vec!["diagnose", p],
        vec!["realize", p],
        vec!["verify-el", p],
        vec!["disjoint", p],
        vec!["prove", q, &a, NOTHING],
    ] {
        ok(
            &format!("{} at {depth}", args[0]),
            &rustdl(1024, env, &args),
        );
    }
}

/// At the default limit a debug build runs `sat` on every shape and the hard-deadline
/// `classify`; the full matrix runs below under a lowered limit, and at the default limit as
/// the ignored pre-release check [`deep_nesting_full_cli_matrix_at_the_default_limit`].
#[test]
fn at_the_limit_every_shape_answers_sat_on_a_1_mib_stack() {
    every_shape_answers(LIMIT, &[], false);
    hard_deadline_classify_answers(LIMIT, &[]);
}

/// The full command matrix under `RUSTDL_MAX_NESTING` = [`LOW`]: the same sized-stack paths
/// as at the default limit, at a depth a debug build answers in seconds, and the refusal one
/// level past it.
#[test]
fn at_a_lowered_limit_every_command_answers_on_a_1_mib_stack() {
    let low = LOW.to_string();
    let env = [("RUSTDL_MAX_NESTING", low.as_str())];
    every_shape_answers(LOW, &env, true);
    hard_deadline_classify_answers(LOW, &env);
    the_other_commands_run(LOW, &env);
    let a = format!("{X}A");
    let f = Fixture::new(&format!("low-{}.owx", LOW + 1), &owx_some(LOW + 1));
    let p = f.0.to_str().unwrap();
    too_deep(
        "lowered",
        &rustdl(1024, &env, &["sat", p, &a]),
        LOW + 1,
        LOW,
    );
}

/// The pre-release check (#707's review): the full command matrix at the default limit, about
/// 20 minutes in a debug build, so ignored. Run it in release:
/// `cargo test --release -p owl-dl-reasoner -p owl-dl-cli --test deep_nesting --test deep_nesting_cli -- --ignored`.
#[test]
#[ignore = "pre-release check (~20 min in debug); run it in release, see the doc comment"]
fn deep_nesting_full_cli_matrix_at_the_default_limit() {
    every_shape_answers(LIMIT, &[], true);
    the_other_commands_run(LIMIT, &[]);
    #[cfg(unix)]
    {
        let a = format!("{X}A");
        for (shape, ext, make) in shapes() {
            if ext == "rdf" {
                continue;
            }
            let f = Fixture::new(&format!("{shape}-8m-{LIMIT}.{ext}"), &make(LIMIT));
            let p = f.0.to_str().unwrap();
            let out = ok(
                &format!("{shape}.{ext} 8 MiB"),
                &rustdl(8192, &[], &["sat", p, &a]),
            );
            let want = if shape == "data" { "sat" } else { "unsat" };
            assert_eq!(out.trim(), want, "{shape}.{ext} 8 MiB");
        }
    }
}

#[test]
fn past_the_limit_every_shape_is_a_clean_error_on_a_1_mib_stack() {
    let a = format!("{X}A");
    for (shape, ext, make) in shapes() {
        // RDF/XML against a lowered limit (its reader is quadratic), OWL/XML the default.
        let limit = if ext == "rdf" { RDF_DEPTH } else { LIMIT };
        let env_limit = limit.to_string();
        let env: &[(&str, &str)] = if ext == "rdf" {
            &[("RUSTDL_MAX_NESTING", &env_limit)]
        } else {
            &[]
        };
        // `data` needs an even depth; it is refused before its meaning matters.
        let past = limit + 2 - usize::from(shape != "data");
        let depths: &[usize] = if ext == "rdf" {
            &[past]
        } else {
            // Under 65,535 XML elements: quick-xml counts element depth in a `u16`, which
            // panics on overflow in a debug build (release wraps and refuses cleanly).
            &[past, 50_000]
        };
        for &depth in depths {
            let f = Fixture::new(&format!("{shape}-{depth}.{ext}"), &make(depth));
            let p = f.0.to_str().unwrap();
            let what = format!("{shape}.{ext} at {depth}");
            let sat = rustdl(1024, env, &["sat", p, &a]);
            too_deep(&format!("{what} sat"), &sat, depth, limit);
            if ext == "rdf" {
                continue;
            }
            let classify = rustdl(1024, env, &["classify", "--json", p]);
            too_deep(&format!("{what} classify"), &classify, depth, limit);
        }
    }
}

#[cfg(unix)]
#[test]
fn on_an_8_mib_stack_too() {
    let a = format!("{X}A");
    // The plain chain here; every shape in the ignored full matrix.
    let f = Fixture::new(&format!("some-8m-{LIMIT}.owx"), &owx_some(LIMIT));
    let p = f.0.to_str().unwrap();
    let out = ok("8 MiB", &rustdl(8192, &[], &["sat", p, &a]));
    assert_eq!(out.trim(), "unsat", "8 MiB");
    let f = Fixture::new("some-8m-over.owx", &owx_some(LIMIT + 1));
    let p = f.0.to_str().unwrap();
    too_deep(
        "8 MiB",
        &rustdl(8192, &[], &["sat", p, &a]),
        LIMIT + 1,
        LIMIT,
    );
}

#[test]
fn rustdl_max_nesting_sets_the_limit() {
    let a = format!("{X}A");
    let at = Fixture::new("env-100.owx", &owx_some(100));
    let over = Fixture::new("env-101.owx", &owx_some(101));
    let past_default = Fixture::new("env-past.owx", &owx_some(LIMIT + 1));
    let low = [("RUSTDL_MAX_NESTING", "100")];
    let out = ok(
        "100 at 100",
        &rustdl(1024, &low, &["sat", at.0.to_str().unwrap(), &a]),
    );
    assert_eq!(out.trim(), "unsat");
    too_deep(
        "100 at 101",
        &rustdl(1024, &low, &["sat", over.0.to_str().unwrap(), &a]),
        101,
        100,
    );
    let high_limit = (LIMIT + 1).to_string();
    let high = [("RUSTDL_MAX_NESTING", high_limit.as_str())];
    let p = past_default.0.to_str().unwrap();
    let out = ok(
        "raised, one past the default",
        &rustdl(1024, &high, &["sat", p, &a]),
    );
    assert_eq!(out.trim(), "unsat");
}

/// The generators are as deep as they claim (`component_depth`'s count).
#[test]
fn the_fixtures_are_as_deep_as_named() {
    for (shape, ext, make) in shapes() {
        for depth in [2, 10, 64] {
            let src = make(depth);
            let cfg = horned_owl::io::ParserConfiguration::default;
            let onto: horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr> = if ext
                == "owx"
            {
                horned_owl::io::owx::reader::read(&mut src.as_bytes(), cfg())
                    .unwrap()
                    .0
            } else {
                let (o, _): (horned_owl::io::rdf::reader::ConcreteRcRDFOntology, _) =
                    horned_owl::io::rdf::reader::read(&mut src.as_bytes(), cfg().into()).unwrap();
                o.into()
            };
            assert_eq!(
                owl_dl_core::nesting::nesting_depth(&onto),
                depth,
                "{shape}.{ext} at {depth}"
            );
        }
    }
}
