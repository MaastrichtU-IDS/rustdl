//! #667: classify's wedge sees only part of the `ABox`, so its `Sat` models can be blind
//! (#533). D' re-decides a blind model that touches an individual the full `ABox` says
//! something about, on a shared, Horn-saturated, `ABox`-seeded base: a re-decision that
//! comes out `Unsat` is certified (the base is a consequence of the KB). Negatives
//! first: each positive below is missed without D' (`RUSTDL_CLASSIFY_DPRIME=0`), and the
//! controls must not gain anything. `HermiT` agrees with every expected closure here.
#![allow(clippy::unwrap_used)]

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;
use owl_dl_reasoner::Classification;
use std::fmt::Write as _;

static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn onto(body: &str) -> SetOntology<RcStr> {
    let src = format!(
        "Prefix(:=<http://ex.org/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(\n{body}\n)\n"
    );
    let (o, _) = read_ofn(
        &mut std::io::Cursor::new(src.into_bytes()),
        ParserConfiguration::default(),
    )
    .unwrap();
    o
}

/// Classify `body` with D' on (the default) or off.
fn run(body: &str, dprime: bool) -> Classification {
    run_env(body, dprime, &[])
}

/// As [`run`], with `extra` variables set for the call.
#[allow(unsafe_code)]
fn run_env(body: &str, dprime: bool, extra: &[(&str, &str)]) -> Classification {
    let _g = ENV_LOCK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let key = "RUSTDL_CLASSIFY_DPRIME";
    let mut keys: Vec<&str> = vec![key];
    keys.extend(extra.iter().map(|(k, _)| *k));
    let priors: Vec<Option<std::ffi::OsString>> = keys.iter().map(std::env::var_os).collect();
    // SAFETY: every test here holds ENV_LOCK while the variables are set.
    unsafe {
        if dprime {
            std::env::remove_var(key);
        } else {
            std::env::set_var(key, "0");
        }
        for (k, v) in extra {
            std::env::set_var(k, v);
        }
    }
    let c = owl_dl_reasoner::classify(&onto(body)).unwrap();
    // SAFETY: as above.
    unsafe {
        for (k, prior) in keys.iter().zip(priors) {
            match prior {
                Some(v) => std::env::set_var(k, v),
                None => std::env::remove_var(k),
            }
        }
    }
    c
}

fn iri(c: &str) -> String {
    format!("http://ex.org/{c}")
}

fn sub(c: &Classification, a: &str, b: &str) -> bool {
    c.is_subclass(&iri(a), &iri(b))
}

fn unsat(c: &Classification, a: &str) -> bool {
    c.unsatisfiable_classes().contains(&iri(a).as_str())
}

/// Assert `pairs` hold with D' and do not hold without it (the miss the fix recovers). Without
/// the contexts of the saturation, which derive some of them by themselves.
fn recovered(name: &str, body: &str, pairs: &[(&str, &str)]) {
    let no_contexts = &[("RUSTDL_SAT_INVERSE", "0")];
    let on = run_env(body, true, no_contexts);
    let off = run_env(body, false, no_contexts);
    for &(a, b) in pairs {
        assert!(sub(&on, a, b), "{name}: {a} ⊑ {b} with D'\n{body}");
        assert!(
            !sub(&off, a, b),
            "{name}: {a} ⊑ {b} is a miss without D'\n{body}"
        );
    }
}

const DECL_ABCD: &str = "Declaration(Class(:A)) Declaration(Class(:B)) Declaration(Class(:C)) \
    Declaration(Class(:D)) Declaration(Class(:E)) Declaration(Class(:X))";

/// #667, first file: every `E` reaches `a4` by `t`, so does `a1`; inverse
/// functionality makes every `E` equal to `a1`, which is a `D`.
#[test]
fn issue_667_e_sub_d() {
    let body = format!(
        "{DECL_ABCD} Declaration(ObjectProperty(:t)) Declaration(NamedIndividual(:a1)) \
         Declaration(NamedIndividual(:a4)) InverseFunctionalObjectProperty(:t) \
         SubClassOf(:E ObjectHasValue(:t :a4)) ClassAssertion(:D :a1) \
         ObjectPropertyAssertion(:t :a1 :a4)"
    );
    recovered("667/1", &body, &[("E", "D")]);
}

/// #667, second file: `C ⊑ A` and `C ⊑ D` through a functional and inverse-functional
/// self-loop on the nominal (needs #669's merge fix too).
#[test]
fn issue_667_c_sub_a_and_d() {
    let body = format!(
        "{DECL_ABCD} Declaration(ObjectProperty(:r)) Declaration(NamedIndividual(:a)) \
         FunctionalObjectProperty(:r) InverseFunctionalObjectProperty(:r) \
         SubClassOf(:A ObjectSomeValuesFrom(:r ObjectOneOf(:a))) \
         SubClassOf(:C ObjectIntersectionOf(ObjectSomeValuesFrom(ObjectInverseOf(:r) :A) \
         ObjectSomeValuesFrom(ObjectInverseOf(:r) :D))) ObjectPropertyAssertion(:r :a :a)"
    );
    recovered("667/2", &body, &[("C", "A"), ("C", "D")]);
}

/// Fable's t4: no counting anywhere; `s(a,b)` makes `a` an `∃s.⊤`, whose `∀r⁻.D` types
/// every `X` (`X ⊑ ∃r.{a}`).
#[test]
fn t4_a_universal_through_an_assertion() {
    let body = format!(
        "{DECL_ABCD} Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) \
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) \
         SubClassOf(:X ObjectHasValue(:r :a)) \
         SubClassOf(ObjectSomeValuesFrom(:s owl:Thing) ObjectAllValuesFrom(ObjectInverseOf(:r) :D)) \
         ObjectPropertyAssertion(:s :a :b)"
    );
    recovered("t4", &body, &[("X", "D")]);
}

/// #604's p6: the `ABox` reaches `a` only through a `TBox` domain (`Domain(S, {a})`
/// makes `b = a`), so a gate on "has `ABox` facts" alone would skip it.
#[test]
fn p6_an_individual_tied_to_the_abox_by_the_tbox() {
    let body = format!(
        "{DECL_ABCD} Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) \
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) \
         Declaration(NamedIndividual(:c)) \
         SubClassOf(:X ObjectSomeValuesFrom(:R ObjectOneOf(:a))) SubClassOf(:E ObjectOneOf(:b)) \
         ObjectPropertyAssertion(:S :b :c) ObjectPropertyDomain(:S ObjectOneOf(:a)) \
         SubClassOf(ObjectSomeValuesFrom(:R ObjectSomeValuesFrom(:S owl:Thing)) :D)"
    );
    recovered("p6", &body, &[("X", "D")]);
}

/// Fable's z182: `A5` is unsatisfiable only through the `ABox` (`r1(i3,i3)` with
/// inverse-functional `r1`). Its `ABox` asserts `A3 ⊔ A1` on `i1`, so the saturated base
/// keeps an open disjunction on an individual: D' is skipped there (every probe would
/// redo the case analysis, unbounded in time), and the miss must stay reported. This
/// pins the disjunctive-`ABox` exclusion: without it D' finds `A5` unsatisfiable.
#[test]
fn z182_a_disjunctive_abox_is_skipped_and_stays_signalled() {
    let body = "Declaration(Class(:A0)) Declaration(Class(:A1)) Declaration(Class(:A2)) \
         Declaration(Class(:A3)) Declaration(Class(:A4)) Declaration(Class(:A5)) \
         Declaration(ObjectProperty(:r0)) Declaration(ObjectProperty(:r1)) \
         Declaration(ObjectProperty(:r2)) Declaration(NamedIndividual(:i0)) \
         Declaration(NamedIndividual(:i1)) Declaration(NamedIndividual(:i2)) \
         Declaration(NamedIndividual(:i3)) \
         ClassAssertion(:A0 :i3) ClassAssertion(:A3 :i1) ClassAssertion(:A3 :i3) \
         ClassAssertion(ObjectSomeValuesFrom(:r1 :A1) :i3) \
         ClassAssertion(ObjectUnionOf(:A3 :A1) :i1) DisjointClasses(:A0 :A5) \
         InverseFunctionalObjectProperty(:r1) ObjectPropertyAssertion(:r1 :i3 :i3) \
         SubClassOf(:A0 ObjectOneOf(:i0 :i1)) \
         SubClassOf(:A1 ObjectSomeValuesFrom(ObjectInverseOf(:r2) ObjectOneOf(:i1))) \
         SubClassOf(:A4 ObjectUnionOf(:A3 :A5)) SubClassOf(:A4 ObjectUnionOf(:A5 :A0)) \
         SubClassOf(:A5 ObjectSomeValuesFrom(:r1 ObjectOneOf(:i3))) \
         SubClassOf(ObjectSomeValuesFrom(:r1 ObjectOneOf(:i1)) :A1) \
         SubClassOf(ObjectSomeValuesFrom(:r2 :A5) :A5)";
    let on = run(body, true);
    assert!(
        !unsat(&on, "A5"),
        "z182: D' is skipped on a disjunctive ABox"
    );
    assert!(
        on.stats().wedge_abox_blind && !on.completeness_guaranteed(),
        "z182: the miss stays reported: {:?}",
        on.stats()
    );
}

/// Negative: Fable's s1/s3. The asserted instance of `C` has a richer subtree in the
/// base; a probe node blocked against it lost `C ⊑ D` (round 1). The `TBox` alone
/// entails `C ⊑ D`, and D' must not lose it. `s1c`, the same with the assertion on
/// another class, is the control.
#[test]
fn s1_s3_a_base_subtree_does_not_block_the_probe() {
    let tbox = "Declaration(Class(:C)) Declaration(Class(:D)) Declaration(Class(:E)) \
         Declaration(Class(:F)) Declaration(Class(:G)) Declaration(Class(:K)) \
         Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) \
         Declaration(ObjectProperty(:T)) Declaration(NamedIndividual(:x)) \
         Declaration(NamedIndividual(:a)) SubClassOf(:C ObjectSomeValuesFrom(:R :E)) \
         SubClassOf(:E ObjectSomeValuesFrom(:S :F)) \
         SubClassOf(:F ObjectAllValuesFrom(ObjectInverseOf(:S) :G)) \
         SubClassOf(ObjectSomeValuesFrom(:R :G) :D) \
         SubClassOf(:C ObjectSomeValuesFrom(:T ObjectOneOf(:a)))";
    for (name, extra, more) in [
        ("s1", "ClassAssertion(:C :x)", &[][..]),
        (
            "s3",
            "SubClassOf(:K :C) ClassAssertion(:K :x)",
            &[("K", "D")][..],
        ),
        ("s1c", "ClassAssertion(:F :x)", &[][..]),
    ] {
        let c = run(&format!("{tbox} {extra}"), true);
        assert!(sub(&c, "C", "D"), "{name}: C ⊑ D kept with D'");
        assert!(sub(&c, "E", "G"), "{name}: E ⊑ G kept with D'");
        for &(a, b) in more {
            assert!(sub(&c, a, b), "{name}: {a} ⊑ {b} kept with D'");
        }
    }
}

/// A hub too large for the default probe budget: `X_i ⊑ ∃R.{a0}` with 2000
/// `S`-successors of `a0` and `∃S.⊤ ⊑ ∀R⁻.D`. `HermiT` finds every `X_i ⊑ D`; D' runs out
/// of its deterministic budget, and the miss must stay reported (`wedge_abox_blind`).
#[test]
fn a_hub_beyond_the_budget_stays_signalled() {
    let mut body = String::from(
        "Declaration(Class(:D)) Declaration(ObjectProperty(:R)) Declaration(ObjectProperty(:S)) \
         SubClassOf(ObjectSomeValuesFrom(:S owl:Thing) ObjectAllValuesFrom(ObjectInverseOf(:R) :D))",
    );
    for i in 0..4 {
        let _ = write!(
            body,
            " Declaration(Class(:X{i})) SubClassOf(:X{i} ObjectSomeValuesFrom(:R ObjectOneOf(:a0)))"
        );
    }
    for j in 0..2000 {
        let _ = write!(body, " Declaration(NamedIndividual(:a{j}))");
        if j > 0 {
            let _ = write!(body, " ObjectPropertyAssertion(:S :a0 :a{j})");
        }
    }
    let c = run(&body, true);
    let found = (0..4).filter(|i| sub(&c, &format!("X{i}"), "D")).count();
    if found < 4 {
        assert!(
            c.stats().wedge_abox_blind && !c.completeness_guaranteed(),
            "an unresolved blind model must stay reported: {:?}",
            c.stats()
        );
    }
}

/// Fable's F1 (#673 review): a re-decision that runs out of its step budget is not an
/// `Unsat`. `X` reaches a 900-class `∃s` chain, so its probe stalls; `HermiT` reads the
/// file consistent with no unsatisfiable class. Mapping a stall to `Unsat` makes `X`
/// unsatisfiable and clears the signal, and this test fails.
#[test]
fn a_stalled_probe_is_not_unsat_and_stays_signalled() {
    let mut body = String::from(
        "Declaration(Class(:X)) Declaration(Class(:D)) Declaration(Class(:K)) \
         Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) \
         Declaration(ObjectProperty(:t)) Declaration(ObjectProperty(:u)) \
         Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) \
         Declaration(NamedIndividual(:c1)) Declaration(NamedIndividual(:c2)) \
         InverseFunctionalObjectProperty(:t) ObjectPropertyAssertion(:t :c1 :c2) \
         ObjectPropertyAssertion(:u :a :b) ClassAssertion(:K :a) \
         SubClassOf(:X ObjectSomeValuesFrom(:r ObjectOneOf(:a))) \
         SubClassOf(:X ObjectSomeValuesFrom(:s :Y0)) \
         SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:u ObjectOneOf(:c1))) :D)",
    );
    for i in 0..900 {
        let _ = write!(body, " Declaration(Class(:Y{i}))");
        if i + 1 < 900 {
            let _ = write!(
                body,
                " SubClassOf(:Y{i} ObjectSomeValuesFrom(:s :Y{}))",
                i + 1
            );
        }
    }
    let c = run(&body, true);
    assert!(
        !unsat(&c, "X"),
        "a stalled probe must not make X unsatisfiable"
    );
    assert!(
        c.stats().wedge_abox_blind && !c.completeness_guaranteed(),
        "a stalled probe leaves the blind model reported: {:?}",
        c.stats()
    );
}

/// Fable's F2 (#673 review), fuzz seed 36398: the probe floor (a probe node is never
/// blocked by a base node) is load-bearing. `HermiT`: `A0 ⊑ A9`, `A11 ⊑ A6`,
/// `A4 ⊑ A6`. All three are missed without D', and with D' but without the floor.
const FLOOR_36398: &str = r"
Declaration(Class(:A0))
Declaration(Class(:A1))
Declaration(Class(:A2))
Declaration(Class(:A3))
Declaration(Class(:A4))
Declaration(Class(:A5))
Declaration(Class(:A6))
Declaration(Class(:A7))
Declaration(Class(:A8))
Declaration(Class(:A9))
Declaration(Class(:A10))
Declaration(Class(:A11))
Declaration(Class(:A12))
Declaration(Class(:A13))
Declaration(ObjectProperty(:r0))
Declaration(ObjectProperty(:r1))
Declaration(ObjectProperty(:r2))
Declaration(ObjectProperty(:t0))
Declaration(ObjectProperty(:t1))
Declaration(DataProperty(:d))
Declaration(NamedIndividual(:i0))
Declaration(NamedIndividual(:i1))
Declaration(NamedIndividual(:i2))
Declaration(NamedIndividual(:i3))
Declaration(NamedIndividual(:i4))
Declaration(NamedIndividual(:i5))
ClassAssertion(:A0 :i2)
ClassAssertion(:A10 :i3)
ClassAssertion(:A4 :i2)
ClassAssertion(:A4 :i3)
ClassAssertion(ObjectAllValuesFrom(ObjectInverseOf(:t0) :A6) :i5)
ClassAssertion(ObjectSomeValuesFrom(:r1 :A5) :i2)
ClassAssertion(ObjectSomeValuesFrom(:t1 :A0) :i1)
DifferentIndividuals(:i1 :i0)
EquivalentClasses(:A0 ObjectSomeValuesFrom(ObjectInverseOf(:r1) :A11))
EquivalentClasses(:A1 ObjectHasValue(:r0 :i5))
EquivalentClasses(:A2 ObjectHasValue(:r1 :i5))
EquivalentClasses(:A4 ObjectSomeValuesFrom(:r0 :A9))
EquivalentClasses(:A8 ObjectHasValue(:t1 :i1))
FunctionalDataProperty(:d)
InverseFunctionalObjectProperty(:r1)
ObjectPropertyAssertion(:r2 :i2 :i0)
ObjectPropertyAssertion(:r2 :i3 :i2)
ObjectPropertyDomain(:r1 :A8)
SubClassOf(:A11 ObjectSomeValuesFrom(:r0 ObjectOneOf(:i3)))
SubClassOf(:A13 ObjectSomeValuesFrom(ObjectInverseOf(:r1) ObjectOneOf(:i4)))
SubClassOf(:A2 ObjectAllValuesFrom(ObjectInverseOf(:t1) ObjectOneOf(:i4)))
SubClassOf(:A3 ObjectSomeValuesFrom(:r0 ObjectOneOf(:i1)))
SubClassOf(:A4 ObjectSomeValuesFrom(:r1 :A11))
SubClassOf(:A5 ObjectComplementOf(ObjectSomeValuesFrom(:r1 :A1)))
SubClassOf(:A5 ObjectSomeValuesFrom(ObjectInverseOf(:r1) ObjectOneOf(:i2)))
SubClassOf(:A6 ObjectAllValuesFrom(:r0 :A13))
SubClassOf(ObjectOneOf(:i0) ObjectSomeValuesFrom(:t1 :A5))
SubClassOf(ObjectOneOf(:i1) ObjectSomeValuesFrom(:r1 :A10))
SubClassOf(ObjectSomeValuesFrom(:r0 :A5) :A13)
SubClassOf(ObjectSomeValuesFrom(:r0 :A9) :A5)
SubClassOf(ObjectSomeValuesFrom(:r0 ObjectOneOf(:i5)) :A3)
SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r1) ObjectOneOf(:i4)) :A9)
SubClassOf(ObjectSomeValuesFrom(ObjectInverseOf(:r2) ObjectOneOf(:i4)) :A6)
";

/// Since #675 the classify wedge finds these three without D' as well (its
/// nominal-parent guard refuses the same kind of block), so the floor is pinned with
/// that guard off: both arms run with `RUSTDL_WEDGE_NOMINAL_PARENT_GUARD=0`, and without
/// #896's check of the wedge's models, which finds them too.
#[test]
fn floor_36398_a_base_node_does_not_block_a_probe_node() {
    let pairs = [("A0", "A9"), ("A11", "A6"), ("A4", "A6")];
    let no_675 = [
        ("RUSTDL_WEDGE_NOMINAL_PARENT_GUARD", "0"),
        ("RUSTDL_WEDGE_DISTRUST_INVALID", "0"),
    ];
    let on = run_env(FLOOR_36398, true, &no_675);
    let off = run_env(FLOOR_36398, false, &no_675);
    for (a, b) in pairs {
        assert!(sub(&on, a, b), "floor36398: {a} ⊑ {b} with D'");
        assert!(
            !sub(&off, a, b),
            "floor36398: {a} ⊑ {b} is a miss without D'"
        );
    }
    let default = run(FLOOR_36398, true);
    for (a, b) in pairs {
        assert!(sub(&default, a, b), "floor36398: {a} ⊑ {b} by default");
    }
}

/// Fable's F3 (#673 review): negative controls. Each probe adds a label, a merge or an
/// edge to a base individual (`a`, `b`, `c1`); a probe that leaked its state into the
/// shared base would hand it to the next probe. `HermiT` entails only `P1 ⊑ D` and
/// `P3 ⊑ D2` in `LEAK_A` (`P6 ⊑ D`, `P4 ⊑ D2` in `LEAK_B`, the same axioms with the
/// classes in the reverse order). Not restoring the base after a probe gives 7 and 6
/// false subsumptions here.
const LEAK_A: &str = r"
Declaration(Class(:P1)) Declaration(Class(:P2)) Declaration(Class(:P3)) Declaration(Class(:P4)) Declaration(Class(:P5)) Declaration(Class(:P6))
Declaration(Class(:D)) Declaration(Class(:D2)) Declaration(Class(:D3)) Declaration(Class(:L)) Declaration(Class(:K))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q)) Declaration(ObjectProperty(:t))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) Declaration(NamedIndividual(:c1)) Declaration(NamedIndividual(:c2))
InverseFunctionalObjectProperty(:t)
ObjectPropertyAssertion(:t :c1 :c2)
ObjectPropertyAssertion(:s :a :b)
ClassAssertion(:K :a)
SubClassOf(:P1 ObjectSomeValuesFrom(:r ObjectIntersectionOf(ObjectOneOf(:a) :L)))
SubClassOf(:P2 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r :L) :D)
SubClassOf(:P3 ObjectSomeValuesFrom(:r ObjectIntersectionOf(ObjectOneOf(:a) ObjectOneOf(:b))))
SubClassOf(:P4 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r ObjectOneOf(:b)) :D2)
SubClassOf(:P5 ObjectSomeValuesFrom(ObjectInverseOf(:q) ObjectOneOf(:a)))
SubClassOf(:P6 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:q owl:Thing)) :D3)
";
const LEAK_B: &str = r"
Declaration(Class(:P6)) Declaration(Class(:P5)) Declaration(Class(:P4)) Declaration(Class(:P3)) Declaration(Class(:P2)) Declaration(Class(:P1))
Declaration(Class(:D)) Declaration(Class(:D2)) Declaration(Class(:D3)) Declaration(Class(:L)) Declaration(Class(:K))
Declaration(ObjectProperty(:r)) Declaration(ObjectProperty(:s)) Declaration(ObjectProperty(:q)) Declaration(ObjectProperty(:t))
Declaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) Declaration(NamedIndividual(:c1)) Declaration(NamedIndividual(:c2))
InverseFunctionalObjectProperty(:t)
ObjectPropertyAssertion(:t :c1 :c2)
ObjectPropertyAssertion(:s :a :b)
ClassAssertion(:K :a)
SubClassOf(:P6 ObjectSomeValuesFrom(:r ObjectIntersectionOf(ObjectOneOf(:a) :L)))
SubClassOf(:P5 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r :L) :D)
SubClassOf(:P4 ObjectSomeValuesFrom(:r ObjectIntersectionOf(ObjectOneOf(:a) ObjectOneOf(:b))))
SubClassOf(:P3 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r ObjectOneOf(:b)) :D2)
SubClassOf(:P2 ObjectSomeValuesFrom(ObjectInverseOf(:q) ObjectOneOf(:a)))
SubClassOf(:P1 ObjectSomeValuesFrom(:r ObjectOneOf(:a)))
SubClassOf(ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:q owl:Thing)) :D3)
";

fn no_leak(name: &str, body: &str, entailed: &[(&str, &str)]) {
    let c = run(body, true);
    for p in ["P1", "P2", "P3", "P4", "P5", "P6"] {
        for d in ["D", "D2", "D3", "K", "L"] {
            let want = entailed.contains(&(p, d));
            assert_eq!(sub(&c, p, d), want, "{name}: {p} ⊑ {d} should be {want}");
        }
    }
    for (i, p) in ["P1", "P2", "P3", "P4", "P5", "P6"].iter().enumerate() {
        for q in ["P1", "P2", "P3", "P4", "P5", "P6"].iter().skip(i + 1) {
            assert!(
                !sub(&c, p, q) && !sub(&c, q, p),
                "{name}: {p}, {q} unrelated"
            );
        }
        assert!(!unsat(&c, p), "{name}: {p} is satisfiable");
    }
}

#[test]
fn leak_a_a_probe_does_not_leak_into_the_next() {
    no_leak("leak_a", LEAK_A, &[("P1", "D"), ("P3", "D2")]);
}

#[test]
fn leak_b_a_probe_does_not_leak_into_the_next() {
    no_leak("leak_b", LEAK_B, &[("P6", "D"), ("P4", "D2")]);
}
