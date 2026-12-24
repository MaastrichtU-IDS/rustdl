//! #108 and #840. Pin both the answers and the routing for chain ranges.
#![allow(clippy::unwrap_used)]

use std::process::Command;

fn run(body: &str, command: &str, args: &[&str]) -> String {
    let ofn = format!(
        "Prefix(:=<http://ex.org/>)\nOntology(<http://ex.org/p>\n\
Declaration(Class(:M)) Declaration(Class(:Z)) Declaration(Class(:Hit)) Declaration(Class(:A)) Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:F))\n\
Declaration(ObjectProperty(:a)) Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:u)) Declaration(ObjectProperty(:v))\n\
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n{body}\n)\n"
    );
    // std-only temp file: the workspace has no `tempfile` dep and one test does
    // not justify adding it. Uniqueness via a process-wide counter + pid.
    static N: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let path = std::env::temp_dir().join(format!(
        "rustdl-frag-{}-{}.ofn",
        std::process::id(),
        N.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    std::fs::write(&path, ofn).expect("write fixture");
    let out = Command::new(env!("CARGO_BIN_EXE_rustdl"))
        .arg(command)
        .arg(&path)
        .args(args)
        .output()
        .expect("run rustdl");
    let _ = std::fs::remove_file(&path);
    assert!(out.status.success(), "{command}: {body}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn fragment_of(body: &str) -> String {
    let text = run(body, "classify", &[]);
    text.lines()
        .find(|l| l.starts_with("# fragment:"))
        .expect("banner has a fragment line")
        .trim_start_matches("# fragment: ")
        .split(" (")
        .next()
        .unwrap()
        .to_owned()
}

const NEST: &str =
    "SubClassOf(:C ObjectSomeValuesFrom(:t ObjectSomeValuesFrom(:u ObjectSomeValuesFrom(:v :A))))";

#[test]
fn composed_chain_with_range_leaves_the_fast_path() {
    let frag = fragment_of(&format!(
        "SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)\n\
         SubObjectPropertyOf(ObjectPropertyChain(:r :v) :s)\n\
         ObjectPropertyRange(:s :F)\n{NEST}"
    ));
    assert_ne!(
        frag, "pure-EL",
        "the saturator's range fold cannot form the composed key (t,u,v) ⊑ s; \
         certifying it complete here is the #108 D10 bug"
    );
}

#[test]
fn admitted_chain_shapes_stay_on_the_fast_path() {
    // The last leg independently carries the head range.
    assert_eq!(
        fragment_of(&format!(
            "SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)\nObjectPropertyRange(:r :F)\nObjectPropertyRange(:u :F)\n{NEST}"
        )),
        "pure-EL",
        "covered chain must keep the fast path"
    );
    // composed chains WITHOUT any range
    assert_eq!(
        fragment_of(&format!(
            "SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)\n\
             SubObjectPropertyOf(ObjectPropertyChain(:r :v) :s)\n{NEST}"
        )),
        "pure-EL",
        "composition alone is complete (∃-LHS and domains verified) — rejecting it \
         would cost 16% of the ORE pool the fast path, including corpus-verified `ro`"
    );
    // composed chains + DOMAIN
    assert_eq!(
        fragment_of(&format!(
            "SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)\n\
             SubObjectPropertyOf(ObjectPropertyChain(:r :v) :s)\n\
             ObjectPropertyDomain(:s :F)\n{NEST}"
        )),
        "pure-EL",
        "the domain side of the fold is complete and must keep the fast path"
    );
}

const PATH: &str = "SubClassOf(:A ObjectSomeValuesFrom(:a :M))
SubClassOf(:M ObjectSomeValuesFrom(:r :Z))";
const A: &str = "http://ex.org/A";
const HIT: &str = "http://ex.org/Hit";
const CHAIN: &str = "SubObjectPropertyOf(ObjectPropertyChain(:a :r) :t)";
const RANGE: &str = "ObjectPropertyRange(:t :D)";

fn classify(body: &str) -> serde_json::Value {
    serde_json::from_str(&run(
        body,
        "classify",
        &["--json", "--pair-timeout-ms", "0"],
    ))
    .unwrap()
}

#[test]
fn last_role_must_cover_every_head_range() {
    // E is covered, but the missing D still makes A empty.
    let body = format!(
        "{PATH} {CHAIN} {RANGE}
        ObjectPropertyRange(:t :E) ObjectPropertyRange(:r :E)
        DisjointClasses(:Z :D)"
    );
    let h = classify(&body);
    assert_eq!(h["completeness_guaranteed"], false);
    assert_eq!(h["unsatisfiable"], serde_json::json!([A]));
    assert_eq!(run(&body, "sat", &[A]).trim(), "unsat");
}

#[test]
fn covered_composed_chain_stays_on_the_fast_path() {
    let body = format!(
        "SubObjectPropertyOf(ObjectPropertyChain(:t :u) :r)
        SubObjectPropertyOf(ObjectPropertyChain(:r :v) :s)
        ObjectPropertyRange(:s :F) ObjectPropertyRange(:v :F) {NEST}"
    );
    assert_eq!(fragment_of(&body), "pure-EL");
    assert_eq!(classify(&body)["completeness_guaranteed"], true);
}

#[test]
fn chain_range_across_two_axioms_requires_tableau() {
    for (legs, range, extra) in [
        (":a :r", RANGE, ""),
        (
            ":a :r",
            "ObjectPropertyRange(:u :D)",
            "SubObjectPropertyOf(:t :u)",
        ),
        (
            ":a :r",
            "ObjectPropertyRange(:u :D)",
            "EquivalentObjectProperties(:t :u)",
        ),
        (":u :r", RANGE, "SubObjectPropertyOf(:a :u)"),
        (":a :u", RANGE, "SubObjectPropertyOf(:r :u)"),
        (":a :r", RANGE, "TransitiveObjectProperty(:a)"),
        (":a :r", RANGE, "TransitiveObjectProperty(:r)"),
        (
            ":a :r",
            "ObjectPropertyRange(ObjectInverseOf(:u) :D)",
            "InverseObjectProperties(:t :u)",
        ),
        (":a :r", RANGE, "ObjectPropertyRange(:r :Z)"),
        (
            ":a :r",
            RANGE,
            "ObjectPropertyRange(ObjectInverseOf(:r) :D)",
        ),
    ] {
        let body = format!(
            "{PATH}\nSubObjectPropertyOf(ObjectPropertyChain({legs}) :t)\n{range}\n{extra}\nDisjointClasses(:Z :D)"
        );
        let h = classify(&body);
        assert_eq!(h["completeness_guaranteed"], false, "{body}");
        assert_eq!(h["unsatisfiable"], serde_json::json!([A]), "{body}");
        assert_eq!(run(&body, "sat", &[A]).trim(), "unsat", "{body}");
    }
}

#[test]
fn chain_range_subsumption_reaches_every_query_surface() {
    let body = format!(
        "{PATH}\n{CHAIN}\n{RANGE}\nSubClassOf(ObjectSomeValuesFrom(:a ObjectSomeValuesFrom(:r :D)) :Hit)"
    );
    let h = classify(&body);
    assert_eq!(h["direct_subsumptions"], serde_json::json!([[A, HIT]]));
    assert_eq!(h["completeness_guaranteed"], false);
    assert_eq!(run(&body, "subclass", &[A, HIT]).trim(), "yes");
    assert!(run(&body, "explain", &[A, HIT]).contains("yes — answered by tableau"));
    let control = body.replace(RANGE, "");
    assert_eq!(run(&control, "subclass", &[A, HIT]).trim(), "no");
}

#[test]
fn last_leg_range_and_chain_controls() {
    let base = format!("{PATH}\nDisjointClasses(:Z :D)");
    for rules in [
        format!("{CHAIN} ObjectPropertyRange(:r :D)"),
        format!("{CHAIN} {RANGE} SubObjectPropertyOf(:r :u) ObjectPropertyRange(:u :D)"),
        format!("{CHAIN} {RANGE} EquivalentObjectProperties(:r :u) SubObjectPropertyOf(:u :t)"),
        format!("TransitiveObjectProperty(:r) SubObjectPropertyOf(:r :t) {RANGE}"),
    ] {
        let body = format!("{base}\n{rules}");
        assert_eq!(fragment_of(&body), "pure-EL", "{body}");
        assert_eq!(run(&body, "sat", &[A]).trim(), "unsat", "{body}");
    }
    let universal = format!("{base}\n{CHAIN}\nSubClassOf(owl:Thing ObjectAllValuesFrom(:t :D))");
    assert_eq!(run(&universal, "sat", &[A]).trim(), "unsat");
    let abox =
        format!("{base}\n{CHAIN}\n{RANGE}\nDeclaration(NamedIndividual(:i)) ClassAssertion(:A :i)");
    assert_eq!(run(&abox, "consistent", &[]).trim(), "inconsistent");
    let reversed = format!("{base}\n{CHAIN}\nObjectPropertyRange(ObjectInverseOf(:t) :D)");
    assert_eq!(run(&reversed, "sat", &[A]).trim(), "sat");
}
