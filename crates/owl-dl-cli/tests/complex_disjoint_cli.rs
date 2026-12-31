//! #600: the wedge clausifier defers a `DisjointClasses` / `DisjointUnion` member it
//! cannot encode as a body (`∀`, `≤n`, `≥n`, …) and a `DisjointUnion` covering with
//! any complex member. Both wedges trust their `Sat`, so `consistent` and `classify`
//! miss inconsistencies, unsatisfiable classes and subsumptions the main tableau
//! (`sat`, `subclass`) finds. The fix, `RUSTDL_CLAUSIFY_COMPLEX_DISJOINT`, is on by
//! default since #613, which runs the weaker clause set first and the full one under
//! its own budget (`RUSTDL_COMPLEX_DISJOINT_VERIFY_MS`). Every expected answer below
//! was checked against HermiT (and Konclude for the issue's repros).
//!
//! Negatives first: each case runs through the command that showed the miss, at the
//! default, and with the flag off (`=0`) it must show the old miss.
//! Then non-entailment controls (a covering with a disjunct missing would be an
//! unsound positive), and justify's minimality, which the fix moves.
#![allow(clippy::unwrap_used)]
#![allow(clippy::doc_markdown)]

mod early;

use std::path::PathBuf;
use std::process::Command;

const NS: &str = "http://ex/#";
/// #600's fix, on by default since #613. Every "fixed" arm runs at the default; every
/// "old miss" arm turns it off, so these tests also pin that `=0` still misses.
const OFF: (&str, &str) = ("RUSTDL_CLAUSIFY_COMPLEX_DISJOINT", "0");
/// #613: no budget for the full (second-tier) run, so every answer is the weaker
/// run's and `complex_disjoint_unverified` must say so.
const NO_FULL_RUN: (&str, &str) = ("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "0");

struct Fixture(PathBuf);

impl Fixture {
    fn new(body: &str, tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "rustdl-complex-disjoint-{}-{tag}.ofn",
            std::process::id()
        ));
        std::fs::write(
            &path,
            format!(
                "Prefix(:=<http://ex/#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
                 Ontology(<http://ex/cd>\n\
                 Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C))\n\
                 Declaration(Class(:D)) Declaration(Class(:E))\n\
                 Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s))\n\
                 Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:c))\n\
                 {body}\n)"
            ),
        )
        .unwrap();
        Self(path)
    }

    fn path(&self) -> &str {
        self.0.to_str().unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn run(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    cmd.args(args);
    for (k, v) in env {
        cmd.env(k, v);
    }
    early::output(&mut cmd)
}

fn json(args: &[&str], env: &[(&str, &str)]) -> serde_json::Value {
    let out = run(args, env);
    assert!(out.status.success(), "{args:?} {env:?}: {out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// `consistent --json`'s decided verdict, as #605 does it: only exit 0 with
/// `incomplete: false` is a verdict. Exit 3 is a give-up (printed as `consistent:
/// true`, its sound direction, but not a proof), and accepting it would make the FP
/// control and the default-flag arms vacuous. A give-up is retried (host load can cut the
/// wedge), up to 3 attempts; never decided fails. The fallback deadline is raised too.
fn consistent(f: &Fixture, env: &[(&str, &str)]) -> bool {
    let mut env = env.to_vec();
    env.push(("RUSTDL_CONSISTENCY_FALLBACK_MS", "600000"));
    let mut last = None;
    for attempt in 1..=3 {
        let out = run(&["consistent", "--json", f.path()], &env);
        let v: Option<serde_json::Value> = serde_json::from_slice(&out.stdout).ok();
        if let Some(v) = v
            .as_ref()
            .filter(|v| out.status.code() == Some(0) && v["incomplete"] == false)
        {
            return v["consistent"].as_bool().unwrap();
        }
        eprintln!("consistent not decided on attempt {attempt} (host load?): retrying");
        last = Some(out);
    }
    panic!("consistent never decided in 3 attempts {env:?}: {last:?}");
}

/// `classify --json` with no per-pair deadline, so every answer is decided: at the
/// 5 ms default a loaded host cut pairs (`incomplete: true`) and the positive
/// assertions below missed. The default-flag misses do not depend on timing: they come
/// from the wedge's trusted `Sat` on the weaker clause set.
fn classify(f: &Fixture, env: &[(&str, &str)]) -> serde_json::Value {
    let v = json(
        &["classify", "--json", "--pair-timeout-ms", "0", f.path()],
        env,
    );
    assert_eq!(v["incomplete"], false, "{env:?}: {v}");
    v
}

fn unsat(v: &serde_json::Value, class: &str) -> bool {
    v["unsatisfiable"]
        .as_array()
        .unwrap()
        .iter()
        .any(|c| c == &format!("{NS}{class}"))
}

fn has_row(v: &serde_json::Value, sub: &str, sup: &str) -> bool {
    let want = serde_json::json!([format!("{NS}{sub}"), format!("{NS}{sup}")]);
    v["direct_subsumptions"].as_array().unwrap().contains(&want)
}

/// `disjoint-union-covering` (ABox) and `disjoint-antecedent` (ABox): inconsistent.
#[test]
fn inconsistent_abox_forms_are_found() {
    for (tag, body) in [
        (
            "du",
            "DisjointUnion(:C :A ObjectSomeValuesFrom(:r :B))\n\
             ClassAssertion(:C :c) ClassAssertion(ObjectComplementOf(:A) :c)\n\
             ClassAssertion(ObjectAllValuesFrom(:r ObjectComplementOf(:B)) :c)",
        ),
        (
            "dc",
            "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n\
             ClassAssertion(:A :a) ClassAssertion(ObjectAllValuesFrom(:r :B) :a)",
        ),
    ] {
        let f = Fixture::new(body, &format!("incons-{tag}"));
        assert!(!consistent(&f, &[]), "{tag}: consistent");
        assert_eq!(classify(&f, &[])["consistent"], false, "{tag}: classify");
        assert!(consistent(&f, &[OFF]), "{tag}: `=0` shows the old miss");
    }
}

/// The TBox forms, and the shape diversity: each `D` is unsatisfiable (HermiT).
#[test]
fn unsatisfiable_classes_are_found() {
    for (tag, body) in [
        (
            "du-covering",
            "DisjointUnion(:C :A ObjectSomeValuesFrom(:r :B))\n\
             SubClassOf(:D :C) SubClassOf(:D ObjectComplementOf(:A))\n\
             SubClassOf(:D ObjectAllValuesFrom(:r ObjectComplementOf(:B)))",
        ),
        (
            "dc-forall",
            "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n\
             SubClassOf(:D :A) SubClassOf(:D ObjectAllValuesFrom(:r :B))",
        ),
        (
            "du-two-hard-members",
            "DisjointUnion(:C :A ObjectAllValuesFrom(:r :B) ObjectMaxCardinality(1 :s :B))\n\
             SubClassOf(:D ObjectAllValuesFrom(:r :B)) SubClassOf(:D ObjectMaxCardinality(1 :s :B))",
        ),
        (
            "dc-soft-trigger",
            "DisjointClasses(:E ObjectIntersectionOf(:A ObjectAllValuesFrom(:r :B)))\n\
             SubClassOf(:D :E) SubClassOf(:D :A) SubClassOf(:D ObjectAllValuesFrom(:r :B))",
        ),
        (
            "dc-min",
            "DisjointClasses(:A ObjectMinCardinality(2 :r :B))\n\
             SubClassOf(:D :A) SubClassOf(:D ObjectMinCardinality(2 :r :B))",
        ),
        (
            "dc-or-member",
            "DisjointClasses(:E ObjectUnionOf(:B ObjectAllValuesFrom(:r :B)))\n\
             SubClassOf(:D :E) SubClassOf(:D ObjectAllValuesFrom(:r :B))",
        ),
    ] {
        let f = Fixture::new(body, &format!("unsat-{tag}"));
        assert!(
            unsat(&classify(&f, &[]), "D"),
            "{tag}: classify misses D ⊑ ⊥"
        );
        assert!(
            !unsat(&early::without(|| classify(&f, &[OFF])), "D"),
            "{tag}: `=0` shows the old miss"
        );
        // Control through the main tableau: `sat` decides it either way.
        let out = run(&["sat", f.path(), &format!("{NS}D")], &[]);
        assert_eq!(
            String::from_utf8_lossy(&out.stdout).trim(),
            "unsat",
            "{tag}"
        );
    }
}

/// `disjoint-union-member`: `D ⊑ ∀r.B` and `∀r.B` a member of `C`'s union, so `D ⊑ C`.
#[test]
fn a_complex_member_is_a_subclass_of_the_union() {
    let f = Fixture::new(
        "DisjointUnion(:C :A ObjectAllValuesFrom(:r :B))\n\
         SubClassOf(:D ObjectAllValuesFrom(:r :B))",
        "member",
    );
    assert!(
        has_row(&classify(&f, &[]), "D", "C"),
        "classify misses D ⊑ C"
    );
    assert!(
        !has_row(&classify(&f, &[OFF]), "D", "C"),
        "`=0`: the old miss"
    );
}

/// Non-entailment controls: the covering must be the whole union (a missing
/// disjunct would make `C ⊑ A`), and disjointness must not reach a class that is in
/// only one member.
#[test]
fn nothing_is_entailed_beyond_the_axioms() {
    let f = Fixture::new("DisjointUnion(:C :A ObjectSomeValuesFrom(:r :B))", "fp-du");
    let v = classify(&f, &[]);
    assert!(!has_row(&v, "C", "A"), "C ⋢ A: {v}");
    assert!(has_row(&v, "A", "C"), "A ⊑ C: {v}");
    assert!(!unsat(&v, "C"), "C satisfiable: {v}");
    let f = Fixture::new(
        "DisjointClasses(:A ObjectAllValuesFrom(:r :B)) SubClassOf(:D :A)",
        "fp-dc",
    );
    let v = classify(&f, &[]);
    assert!(
        !unsat(&v, "A") && !unsat(&v, "D"),
        "A and D satisfiable: {v}"
    );
    assert!(consistent(
        &Fixture::new(
            "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n\
             ClassAssertion(:A :a) ObjectPropertyAssertion(:r :a :c)\n\
             ClassAssertion(ObjectComplementOf(:B) :c)",
            "fp-dc-abox",
        ),
        &[]
    ));
}

/// The full clause set leaves nothing deferred on `DisjointClasses(A, ∀r.B)`, so the
/// classify wedge's clause shape is Horn (`A → ∃r.Q`) and classify's full tier reads
/// `Horn` (with `=0` it reads `OutOfFragment`). Horn is a clause-shape label, not a
/// completeness claim (#124), but justify's `minimal_guaranteed` admits it. #613:
/// justify's oracle can be answered by the weaker tier, where those axioms are
/// deferred, so outside the full tier `analyze_fragment` reads `OutOfFragment` on an
/// ontology with a fallback site, and the shift does NOT reach justify. Pinned so a
/// change of either is visible.
#[test]
fn the_horn_shift_reaches_classify_but_not_justify() {
    let f = Fixture::new(
        "DisjointClasses(:A ObjectAllValuesFrom(:r :B)) SubClassOf(:D :A)",
        "horn",
    );
    let q = ["justify", "--json", f.path(), "subclass"];
    let (d, a) = (format!("{NS}D"), format!("{NS}A"));
    let args = [q[0], q[1], q[2], q[3], d.as_str(), a.as_str()];
    assert_eq!(json(&args, &[])["minimal"], false);
    assert_eq!(json(&args, &[OFF])["minimal"], false);
    let fragment = |env: &[(&str, &str)]| {
        let out = run(&["classify", f.path()], env);
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        text.lines()
            .find(|l| l.starts_with("# fragment:"))
            .map(str::to_owned)
            .unwrap_or_default()
    };
    assert!(fragment(&[]).contains("Horn"), "{}", fragment(&[]));
    assert!(
        fragment(&[OFF]).contains("out-of-EL"),
        "{}",
        fragment(&[OFF])
    );
}

/// #600 review (cost canary): a trigger-less fallback (no body-encodable conjunct) is a
/// `⊤`-bodied disjunctive clause, and classify cost grew exponentially in their number
/// (Fable's generator: 5 axioms 1 s, 8 cut, 32 a timeout; main 0.02 s). Past
/// `TRIGGERLESS_FALLBACK_CAP` they are deferred and counted, so K = 32 finishes uncut,
/// with every row the default arm (main's behaviour) finds.
#[test]
fn many_trigger_less_axioms_do_not_blow_up() {
    use std::fmt::Write as _;
    const K: usize = 32;
    let cap = owl_dl_core::clause::TRIGGERLESS_FALLBACK_CAP;
    for (tag, shape) in [
        (
            "hard-pair",
            "DisjointClasses(ObjectAllValuesFrom(:r{i} :B{i}) ObjectAllValuesFrom(:s{i} :C{i}))",
        ),
        (
            "max-pair",
            "DisjointClasses(ObjectMaxCardinality(1 :r{i} :B{i}) ObjectMaxCardinality(1 :s{i} :C{i}))",
        ),
        // `∀r.B ⊑ U` is the trigger-less part; `A ⊑ U` is a told row.
        (
            "du-member",
            "DisjointUnion(:U{i} :A{i} ObjectAllValuesFrom(:r{i} :B{i}))",
        ),
        // #693: the member is split; `D ⊑ U` is emitted uncapped and the
        // trigger-less rest `∀r.B ⊑ U` still takes the slot.
        (
            "du-union-member",
            "DisjointUnion(:U{i} :A{i} ObjectUnionOf(:D{i} ObjectAllValuesFrom(:r{i} :B{i})))",
        ),
        // #711 review, the cost guard: an `And` of 3 unions whose soft classes every
        // axiom shares has 7 soft disjuncts per site. Split without a bound, each is a
        // triggered disjunctive clause on `S0`/`S1`/`S2`, and the full tier ran into its
        // 30 s budget (`complex_disjoint_unverified` > 0). Past `SPLIT_SOFT_PER_SITE`
        // the site takes the whole-axiom path, as main does.
        (
            "du-shared-soft",
            "DisjointUnion(:U{i} :A{i} ObjectIntersectionOf(\
             ObjectUnionOf(:S0 ObjectAllValuesFrom(:r{i} :C)) \
             ObjectUnionOf(:S1 ObjectAllValuesFrom(:s{i} :C)) \
             ObjectUnionOf(:S2 ObjectAllValuesFrom(:q{i} :C))))",
        ),
    ] {
        let mut body = String::new();
        for n in 1..20 {
            let _ = writeln!(
                body,
                "SubClassOf(:N{n} ObjectSomeValuesFrom(:t :N{}))",
                n - 1
            );
        }
        // #711 review: an atomic chain into the shared soft classes, so that many
        // classes fire the clauses those triggers carry (`du-shared-soft`).
        for n in 1..20 {
            let _ = writeln!(body, "SubClassOf(:X{} :X{n})", n - 1);
        }
        body.push_str("SubClassOf(:X19 :S0) SubClassOf(:X19 :S1)\n");
        for i in 0..K {
            let _ = writeln!(body, "{}", shape.replace("{i}", &i.to_string()));
        }
        let f = Fixture::new(&body, &format!("cost-{tag}"));
        // A deadline that only a blow-up reaches: `incomplete` then reads true.
        let args = [
            "classify",
            "--json",
            "--pair-timeout-ms",
            "5000",
            "--global-timeout-ms",
            "120000",
            f.path(),
        ];
        let on = json(&args, &[]);
        assert_eq!(on["incomplete"], false, "{tag}: cut, a blow-up: {on}");
        // The full tier decided (its stats are reported), with the capped ones deferred.
        assert_eq!(on["complex_disjoint_unverified"], 0, "{tag}: {on}");
        assert_eq!(on["wedge_clauses_deferred"], K - cap, "{tag}: {on}");
        let off = json(&args, &[OFF]);
        assert_eq!(off["incomplete"], false, "{tag}: `=0`: {off}");
        if tag == "du-union-member" {
            // `=0` (and main before #693, past the cap) misses `Di ⊑ Ui`: the wedge
            // never saw the member. Every row it finds stays, and every `Di ⊑ Ui` is
            // found now.
            let rows = |v: &serde_json::Value| v["direct_subsumptions"].as_array().unwrap().clone();
            let on_rows = rows(&on);
            assert!(
                rows(&off).iter().all(|r| on_rows.contains(r)),
                "{tag}: lost: {on}"
            );
            for i in 0..K {
                assert!(
                    has_row(&on, &format!("D{i}"), &format!("U{i}")),
                    "{tag}: D{i}: {on}"
                );
            }
            for key in ["unsatisfiable", "equivalent_groups"] {
                assert_eq!(on[key], off[key], "{tag}: {key} lost or changed");
            }
            continue;
        }
        for key in ["direct_subsumptions", "unsatisfiable", "equivalent_groups"] {
            assert_eq!(on[key], off[key], "{tag}: {key} lost or changed");
        }
        if tag == "du-member" {
            assert!(
                has_row(&on, "A0", "U0") && has_row(&on, "A31", "U31"),
                "{on}"
            );
        }
    }
}

/// The deferral signal at default flags: what #600 leaves deferrable is the antecedent
/// DNF cap (and the reflexive-derived cap). Seven binary unions in an antecedent are
/// 2⁷ = 128 alternatives, over the 64 cap, so classify reports the deferral.
#[test]
fn the_dnf_cap_deferral_is_reported_at_default_flags() {
    use std::fmt::Write as _;
    let mut ors = String::new();
    for i in 0..7 {
        let _ = write!(ors, "ObjectUnionOf(:L{i} :R{i}) ");
    }
    let f = Fixture::new(
        &format!("SubClassOf(ObjectIntersectionOf({ors}) :D)"),
        "dnf-cap",
    );
    let v = classify(&f, &[]);
    assert!(
        v["wedge_clauses_deferred"].as_u64().unwrap() > 0,
        "the DNF-cap deferral is not reported: {v}"
    );
    // Text mode warns, as for refused clauses; the JSON run warns on stderr too.
    for args in [
        vec!["classify", "--pair-timeout-ms", "0", f.path()],
        vec!["classify", "--json", "--pair-timeout-ms", "0", f.path()],
    ] {
        let out = run(&args, &[]);
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("clausifier skipped"), "{args:?}: {err}");
    }
    let out = run(&["classify", "--pair-timeout-ms", "0", f.path()], &[]);
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(text.contains("# wedge clauses deferred: "), "{text}");
    let control = Fixture::new("SubClassOf(ObjectIntersectionOf(:A :B) :D)", "dnf-control");
    let out = run(&["classify", "--pair-timeout-ms", "0", control.path()], &[]);
    assert!(
        !String::from_utf8_lossy(&out.stderr).contains("clausifier skipped"),
        "{out:?}"
    );
}

fn chain_with_one_trigger_less_axiom(tag: &str) -> Fixture {
    chain_with("", tag)
}

/// The sentinel's chain (one trigger-less axiom, a 200-class `∃t` chain) plus `extra`.
fn chain_with(extra: &str, tag: &str) -> Fixture {
    use std::fmt::Write as _;
    let mut body =
        String::from("DisjointClasses(ObjectAllValuesFrom(:r :B) ObjectAllValuesFrom(:s :C))\n");
    body.push_str(extra);
    body.push('\n');
    for n in 1..200 {
        let _ = writeln!(
            body,
            "SubClassOf(:N{n} ObjectSomeValuesFrom(:t :N{}))",
            n - 1
        );
    }
    Fixture::new(&body, tag)
}

/// #613: the cost case the guard exists for. One trigger-less axiom
/// (`DisjointClasses(∀r.B ∀s.C)`, a `⊤`-bodied clause) beside a 200-class `∃t` chain:
/// clausified with the fallback, classify took 24.4 CPU-s and was cut (release), while
/// main (the weaker clause set) is complete in 0.06 s. At the default the weaker run
/// answers first, so classify stays complete with main's answers; the full run is cut
/// here (a 2 s budget) and says so in `complex_disjoint_unverified`, not `incomplete`.
#[test]
fn a_long_chain_with_one_trigger_less_axiom_keeps_mains_answers() {
    early::off();
    let f = chain_with_one_trigger_less_axiom("keeps");
    let args = [
        "classify",
        "--json",
        "--global-timeout-ms",
        "120000",
        f.path(),
    ];
    let v = json(&args, &[("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "2000")]);
    assert_eq!(
        v["incomplete"], false,
        "the fallback's cost cut classify: {v}"
    );
    assert!(
        v["complex_disjoint_unverified"].as_u64().unwrap() > 0,
        "a cut full run must be counted: {v}"
    );
    let off = json(&args, &[OFF]);
    for key in ["direct_subsumptions", "unsatisfiable", "equivalent_groups"] {
        assert_eq!(v[key], off[key], "{key}: main's answer lost or changed");
    }
}

/// #600 review (Fable): **the strong form of the cost sentinel.** The chain above,
/// with the full run deciding every pair (`complex_disjoint_unverified == 0`) within
/// the default budget. Needs the wedge's blocking-check cost fixed (#613's part B: the
/// full run spends its time in `find_open_disjunction` → `is_blocked`).
/// `#[ignore]`d because it fails today (with a 120 s global deadline, so it ends). The next test
/// is the same without `early::off`: with a shared model there is nothing left for the wedge.
#[test]
#[ignore = "fails until the wedge's blocking cost is fixed (#613 part B)"]
fn the_wedge_alone_verifies_a_long_chain_with_one_trigger_less_axiom() {
    early::off();
    long_chain_is_verified("wedge");
}

#[test]
fn a_long_chain_with_one_trigger_less_axiom_is_verified() {
    long_chain_is_verified("default");
}

fn long_chain_is_verified(tag: &str) {
    let f = chain_with_one_trigger_less_axiom(tag);
    let args = [
        "classify",
        "--json",
        "--global-timeout-ms",
        "120000",
        f.path(),
    ];
    let v = json(&args, &[]);
    assert_eq!(v["incomplete"], false, "{v}");
    assert_eq!(v["complex_disjoint_unverified"], 0, "{v}");
    let off = json(&args, &[OFF]);
    for key in ["direct_subsumptions", "unsatisfiable", "equivalent_groups"] {
        assert_eq!(v[key], off[key], "{key}");
    }
}

/// #613: with no budget for the full run, every answer is the weaker run's (main's,
/// the old miss), and each surface counts it: classify, consistent, realize.
#[test]
fn a_skipped_full_run_is_counted_on_every_surface() {
    let f = Fixture::new(
        "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n\
         SubClassOf(:D :A) SubClassOf(:D ObjectAllValuesFrom(:r :B))",
        "skip-classify",
    );
    let v = early::without(|| classify(&f, &[NO_FULL_RUN]));
    assert!(!unsat(&v, "D"), "the weaker run's answer: {v}");
    assert!(
        v["complex_disjoint_unverified"].as_u64().unwrap() > 0,
        "{v}"
    );
    let v = classify(&f, &[]);
    assert!(unsat(&v, "D"), "{v}");
    assert_eq!(v["complex_disjoint_unverified"], 0, "{v}");

    let f = Fixture::new(
        "DisjointClasses(:A ObjectAllValuesFrom(:r :B))\n\
         ClassAssertion(:A :a) ClassAssertion(ObjectAllValuesFrom(:r :B) :a)",
        "skip-consistent",
    );
    let out = run(&["consistent", "--json", f.path()], &[NO_FULL_RUN]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(v["consistent"], true, "the weaker run's answer: {v}");
    assert_eq!(v["complex_disjoint_unverified"], 1, "{v}");
    assert!(!consistent(&f, &[]));

    let f = Fixture::new(
        "DisjointUnion(:C :A ObjectAllValuesFrom(:r :B))\n\
         ClassAssertion(ObjectAllValuesFrom(:r :B) :a)",
        "skip-realize",
    );
    let types = |env: &[(&str, &str)]| {
        let v = json(&["realize", "--json", f.path()], env);
        let a = v["individuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["iri"] == format!("{NS}a"))
            .cloned()
            .unwrap();
        (a["types"].clone(), v["complex_disjoint_unverified"].clone())
    };
    let (t, u) = types(&[NO_FULL_RUN]);
    assert!(
        !t.as_array().unwrap().contains(&format!("{NS}C").into()),
        "{t}"
    );
    assert_eq!(u, 1);
    let (t, u) = types(&[]);
    assert!(
        t.as_array().unwrap().contains(&format!("{NS}C").into()),
        "{t}"
    );
    assert_eq!(u, 0);
}

/// #613 review: the cut arms with a non-zero budget. On the chain with one individual
/// the full tier is cut (a 300 ms budget) while the weaker one decides at once; every
/// surface keeps main's answer (`=0`) and counts the cut: consistent, realize, the
/// single queries' consistency step (through `instance` / `instances`, whose lazy
/// check reaches it deterministically), and diagnose.
#[test]
fn a_cut_full_run_keeps_mains_answers_on_every_surface() {
    let f = chain_with("ClassAssertion(:N199 :a)", "cut-surfaces");
    let cut = [("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "300")];
    let v = json(&["consistent", "--json", f.path()], &cut);
    assert_eq!(v["consistent"], true, "{v}");
    assert_eq!(v["complex_disjoint_unverified"], 1, "{v}");

    let realize = |env: &[(&str, &str)]| json(&["realize", "--json", f.path()], env);
    let (on, off) = (realize(&cut), realize(&[OFF]));
    assert_eq!(on["complex_disjoint_unverified"], 1, "{on}");
    assert_eq!(on["individuals"], off["individuals"], "main's types");

    // `a ∈ N199` is told, so `instance` answers yes and runs the lazy consistency
    // check, which reaches the two-tier consistency step in every build profile (a
    // `subclass` pair can be decided before it: the query wedge answers some in ms).
    let (cls, ind) = (format!("{NS}N199"), format!("{NS}a"));
    for cmd in ["instance", "instances"] {
        let mut args = vec![cmd, f.path(), cls.as_str()];
        if cmd == "instance" {
            args.push(ind.as_str());
        }
        let (on, off) = (run(&args, &cut), run(&args, &[OFF]));
        assert_eq!(
            String::from_utf8_lossy(&on.stdout),
            String::from_utf8_lossy(&off.stdout),
            "{cmd}: main's answer"
        );
        assert!(
            String::from_utf8_lossy(&on.stderr).contains("#613"),
            "{cmd}: {}",
            String::from_utf8_lossy(&on.stderr)
        );
    }

    let out = run(&["diagnose", f.path()], &cut);
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("#613"),
        "diagnose must report the cut: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// #613 review: a full tier cut by its pair timeouts still contributes what it did
/// decide. `D ⊑ A`, `D ⊑ ∀rx.Bx` with `A` disjoint from `∀rx.Bx` makes `D`
/// unsatisfiable (found only with the fallback), beside the chain whose deep probes
/// the full tier cuts. The merge itself is pinned by `classify.rs`'s
/// `complex_disjoint_merge_tests`; this end-to-end form takes ~4 min in a debug build.
#[test]
#[ignore = "slow (~4 min in a debug build); the merge is pinned by unit tests"]
fn a_cut_full_run_keeps_its_positives() {
    let f = chain_with(
        "Declaration(Class(:Bx)) Declaration(ObjectProperty(:rx))\n\
         DisjointClasses(:A ObjectAllValuesFrom(:rx :Bx))\n\
         SubClassOf(:D :A) SubClassOf(:D ObjectAllValuesFrom(:rx :Bx))",
        "cut-positives",
    );
    let v = json(
        &[
            "classify",
            "--json",
            "--pair-timeout-ms",
            "50",
            "--global-timeout-ms",
            "300000",
            f.path(),
        ],
        &[("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "240000")],
    );
    assert_eq!(v["incomplete"], false, "the weaker tier decided: {v}");
    assert!(unsat(&v, "D"), "the full tier's unsat class is kept: {v}");
    assert!(
        v["complex_disjoint_unverified"].as_u64().unwrap() > 0,
        "the full tier was cut: {v}"
    );
}

/// #613 delta review: the single queries' full consistency tier is bounded by the
/// caller's budget as well as its own. With `RUSTDL_CONSISTENCY_FALLBACK_MS=500` and a
/// 10-minute full-tier budget, `instance` on softrange 64 64 plus an individual (whose
/// full tier runs far past 500 ms) must return quickly with main's answer and the
/// count. Without the cap it ran for the whole full-tier budget.
#[test]
fn the_single_query_full_tier_honours_the_callers_budget() {
    use std::fmt::Write as _;
    let mut body = String::from("Declaration(NamedIndividual(:a0))\n");
    for i in 0..64 {
        let _ = writeln!(body, "Declaration(Class(:N{i})) SubClassOf(:N{i} :T)");
        if i > 0 {
            let _ = writeln!(
                body,
                "SubClassOf(:N{i} ObjectSomeValuesFrom(:t :N{}))",
                i - 1
            );
        }
        let _ = writeln!(
            body,
            "ObjectPropertyRange(:r{i} :T) DisjointClasses(:T ObjectAllValuesFrom(:r{i} :B{i}))"
        );
    }
    body.push_str("ClassAssertion(:N63 :a0)\n");
    let f = Fixture::new(&body, "caller-budget");
    let (cls, ind) = (format!("{NS}N63"), format!("{NS}a0"));
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rustdl"));
    cmd.args(["instance", f.path(), &cls, &ind])
        .env("RUSTDL_CONSISTENCY_FALLBACK_MS", "500")
        .env("RUSTDL_COMPLEX_DISJOINT_VERIFY_MS", "600000")
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let started = std::time::Instant::now();
    let mut child = cmd.spawn().unwrap();
    while child.try_wait().unwrap().is_none() {
        if started.elapsed() > std::time::Duration::from_secs(120) {
            let _ = child.kill();
            panic!("the full tier ignored the caller's 500 ms budget");
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "yes");
    assert!(
        String::from_utf8_lossy(&out.stderr).contains("#613"),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

/// #693 (m0, delta-minimised from a fuzz seed): `C2 ⊑ C4` comes from the union member
/// `C2 ⊔ ∀s1.C2` of `C4`'s `DisjointUnion`; with `s1⁻ ⊑ n0`, `C4 ⊑ ∀s1.∃n0.C4 ⊑ C3`,
/// and `C3` is disjoint from `C2`, so `C2` is unsatisfiable. Four trigger-less sites
/// spend #600's cap of 2, and the union member was deferred whole, so the wedge's
/// trusted `Sat` missed it. The split emits `C2 ⊑ C4` uncapped. HermiT: `C2`
/// unsatisfiable, `C1 ⊑ C4 ⊑ C3`; without `s1⁻ ⊑ n0` (the negative), `C2` is
/// satisfiable, `C2 ⊑ C4`, `C1 ⊑ C4`, and `C4 ⋢ C3`.
const M0_TAIL: &str = "DisjointClasses(:C3 :C2)\n\
     DisjointUnion(:C3 ObjectAllValuesFrom(:s1 ObjectSomeValuesFrom(:n0 :C4))\n\
     ObjectAllValuesFrom(:s0 ObjectAllValuesFrom(:n0 ObjectUnionOf(:C0 :C2))))\n\
     DisjointUnion(:C4 :C1 ObjectUnionOf(:C2 ObjectAllValuesFrom(:s1 :C2)))";

#[test]
fn a_union_member_with_a_horn_disjunct_reaches_the_wedge() {
    let f = Fixture::new(
        &format!("SubObjectPropertyOf(ObjectInverseOf(:s1) :n0)\n{M0_TAIL}"),
        "693-m0",
    );
    let v = classify(&f, &[]);
    assert!(unsat(&v, "C2"), "C2 unsat missed: {v}");
    assert!(has_row(&v, "C4", "C3") && has_row(&v, "C1", "C4"), "{v}");
    // The trigger-less rest is still deferred, and still reported. (Not an exact count:
    // when the full tier reads as cut, the weaker tier's stats are reported.)
    assert!(v["wedge_clauses_deferred"].as_u64().unwrap() >= 1, "{v}");
    assert_eq!(v["completeness_guaranteed"], false, "{v}");
    // Negative: without the role inclusion nothing is unsatisfiable, and the member's
    // Horn half is a row (it was missed too, before the split).
    let neg = Fixture::new(M0_TAIL, "693-m0-neg");
    let v = classify(&neg, &[]);
    assert!(!unsat(&v, "C2"), "FP: {v}");
    assert!(has_row(&v, "C2", "C4") && has_row(&v, "C1", "C4"), "{v}");
    assert!(!has_row(&v, "C4", "C3"), "FP: {v}");
}

/// #711 review, end-to-end shapes the split reaches beyond a plain union member (each
/// checked against HermiT), with the cap spent by two filler pairs:
/// - a member under an intersection, `(C2 ⊔ ∀s1.C2) ⊓ ∀s3.C7` (m3): `C2` unsat;
/// - a member `(B ⊓ (G ⊔ ∀r.C)) ⊔ ∀s.E`, whose DNF has two soft disjuncts `B ⊓ G` and
///   `B ⊓ ∀r.C`: `K ≡ B ⊓ G` and `Z ≡ B ⊓ ∀r.C` are under `U`, `W ≡ A ⊓ B ⊓ G` is
///   unsatisfiable, and (the negatives) `X ⊑ B` and `Y ⊑ G` are not under `U`.
#[test]
fn split_shapes_under_an_intersection_reach_the_wedge() {
    let m3 = Fixture::new(
        &format!(
            "SubObjectPropertyOf(ObjectInverseOf(:s1) :n0)\n\
             SubClassOf(:C2 ObjectAllValuesFrom(:s3 :C7))\n\
             {}",
            M0_TAIL.replace(
                "DisjointUnion(:C4 :C1 ObjectUnionOf(:C2 ObjectAllValuesFrom(:s1 :C2)))",
                "DisjointUnion(:C4 :C1 ObjectIntersectionOf(ObjectUnionOf(:C2 \
                 ObjectAllValuesFrom(:s1 :C2)) ObjectAllValuesFrom(:s3 :C7)))",
            )
        ),
        "711-m3",
    );
    let v = classify(&m3, &[]);
    assert!(unsat(&v, "C2"), "C2 unsat missed: {v}");
    assert!(has_row(&v, "C4", "C3"), "{v}");
    let s3 = Fixture::new(
        "DisjointClasses(ObjectAllValuesFrom(:f1 :P0) ObjectMaxCardinality(1 :g1 :Q0))\n\
         DisjointClasses(ObjectAllValuesFrom(:f2 :P0) ObjectMaxCardinality(1 :g2 :Q0))\n\
         DisjointUnion(:U :A ObjectUnionOf(ObjectIntersectionOf(:B ObjectUnionOf(:G \
         ObjectAllValuesFrom(:r :C))) ObjectAllValuesFrom(:s :E)))\n\
         EquivalentClasses(:K ObjectIntersectionOf(:B :G))\n\
         SubClassOf(:X :B)\n\
         SubClassOf(:Y :G)\n\
         EquivalentClasses(:Z ObjectIntersectionOf(:B ObjectAllValuesFrom(:r :C)))\n\
         EquivalentClasses(:W ObjectIntersectionOf(:A :B :G))",
        "711-s3",
    );
    let v = classify(&s3, &[]);
    assert!(has_row(&v, "K", "U") && has_row(&v, "Z", "U"), "{v}");
    assert!(unsat(&v, "W"), "{v}");
    assert!(!has_row(&v, "X", "U") && !has_row(&v, "Y", "U"), "FP: {v}");
    assert!(!unsat(&v, "K") && !unsat(&v, "Z"), "FP: {v}");
}
