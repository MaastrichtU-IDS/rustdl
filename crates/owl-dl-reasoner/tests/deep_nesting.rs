//! #699: the library answers a class expression nested up to the limit
//! (`owl_dl_core::nesting::max_nesting`, default 30,000) on a 1 MiB caller stack, and refuses a
//! deeper one with `ConversionError::TooDeep`, instead of aborting on a stack overflow.
//!
//! The ontology is built in code, not parsed: parsing and building run on the caller's stack
//! and are the caller's (the CLI and the Python bindings size the parse). Building inserts
//! each component into a hash set, whose derived `Hash` recurses as deep as the expression,
//! and dropping a deep box chain recurses too, so both run on a grown stack here; only the
//! reasoning runs on the 1 MiB one.
#![allow(clippy::unwrap_used)]

use horned_owl::model::{
    Build, ClassExpression as CE, Component, DataRange, MutableOntology, RcStr, SubClassOf,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::ConversionError;
use owl_dl_core::nesting::{DEFAULT_MAX_NESTING, with_stack_for_depth};
use owl_dl_reasoner::ReasonError;
use owl_dl_reasoner::justify::{
    Entailment, PreparedJustifier, find_all_justifications, find_one_justification,
};

const X: &str = "http://ex/#";

/// `A ⊑ ce`, `B ⊑ ⊥`.
fn onto(ce: CE<RcStr>, extra: Vec<Component<RcStr>>) -> SetOntology<RcStr> {
    let b = Build::new_rc();
    let mut o = SetOntology::new_rc();
    o.insert(Component::SubClassOf(SubClassOf {
        sub: CE::Class(b.class(format!("{X}A"))),
        sup: ce,
    }));
    o.insert(Component::SubClassOf(SubClassOf {
        sub: CE::Class(b.class(format!("{X}B"))),
        sup: CE::Class(b.class("http://www.w3.org/2002/07/owl#Nothing")),
    }));
    for c in extra {
        o.insert(c);
    }
    o
}

/// `∃r.∃r.…∃r.B`, `depth` deep.
fn some(depth: usize) -> SetOntology<RcStr> {
    onto(chain(depth, "B"), vec![])
}

/// `∃r.∃r.…∃r.<X{leaf}>`, `depth` deep.
fn chain(depth: usize, leaf: &str) -> CE<RcStr> {
    let b = Build::new_rc();
    let r = b.object_property(format!("{X}r"));
    let mut ce = CE::Class(b.class(format!("{X}{leaf}")));
    for _ in 0..depth {
        ce = CE::ObjectSomeValuesFrom {
            ope: r.clone().into(),
            bce: Box::new(ce),
        };
    }
    ce
}

/// `some` plus `A ⊑ ∃r.∃r.…∃r.C`: two axioms equal down to the leaf, so ordering them
/// (conversion sorts its components) runs horned-owl's derived `Ord` all the way down.
fn twin(depth: usize) -> SetOntology<RcStr> {
    let b = Build::new_rc();
    let other = Component::SubClassOf(SubClassOf {
        sub: CE::Class(b.class(format!("{X}A"))),
        sup: chain(depth, "C"),
    });
    onto(chain(depth, "B"), vec![other])
}

/// The same chain from `¬∀r.¬X`, `∃r.(B ⊔ X)`, `∃r.(C ⊓ X)` and `∃r.X`, `depth` deep.
fn mixed(depth: usize) -> SetOntology<RcStr> {
    let b = Build::new_rc();
    let r = b.object_property(format!("{X}r"));
    let (bc, cc) = (b.class(format!("{X}B")), b.class(format!("{X}C")));
    let some = |x: CE<RcStr>| CE::ObjectSomeValuesFrom {
        ope: r.clone().into(),
        bce: Box::new(x),
    };
    // Built inside out: the step chosen for each level is the cycle read from the top.
    let mut costs = Vec::new();
    let (mut left, mut i) = (depth, 0);
    while left > 0 {
        let cost = [3, 2, 2, 1][i % 4];
        let cost = if cost <= left { cost } else { 1 };
        costs.push(cost);
        left -= cost;
        i += 1;
    }
    let mut ce = CE::Class(bc.clone());
    for (n, cost) in costs.iter().enumerate().rev() {
        ce = match (cost, n % 4) {
            (3, _) => CE::ObjectComplementOf(Box::new(CE::ObjectAllValuesFrom {
                ope: r.clone().into(),
                bce: Box::new(CE::ObjectComplementOf(Box::new(ce))),
            })),
            (2, 1) => some(CE::ObjectUnionOf(vec![CE::Class(bc.clone()), ce])),
            (2, _) => some(CE::ObjectIntersectionOf(vec![CE::Class(cc.clone()), ce])),
            _ => some(ce),
        };
    }
    onto(ce, vec![])
}

/// `∃d.¬¬…¬xsd:integer` with `depth - 1` complements and `d`'s range `xsd:integer`:
/// unsatisfiable for an even `depth`, but dropped by conversion (only shallow data ranges
/// are converted), so it pins the measuring and the passes, not the verdict.
fn data(depth: usize) -> SetOntology<RcStr> {
    let b = Build::new_rc();
    let d = b.data_property(format!("{X}d"));
    let int = b.datatype("http://www.w3.org/2001/XMLSchema#integer");
    let mut dr = DataRange::Datatype(int.clone());
    for _ in 1..depth {
        dr = DataRange::DataComplementOf(Box::new(dr));
    }
    let range = Component::DataPropertyRange(horned_owl::model::DataPropertyRange {
        dp: d.clone(),
        dr: DataRange::Datatype(int),
    });
    onto(CE::DataSomeValuesFrom { dp: d, dr }, vec![range])
}

/// Runs `f` on a thread with a 1 MiB stack, like a Windows main thread.
fn on_1_mib<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// A fixture shape: its name and its builder.
type Shape = (&'static str, fn(usize) -> SetOntology<RcStr>);

fn shapes() -> [Shape; 4] {
    [
        ("some", some),
        ("twin", twin),
        ("mixed", mixed),
        ("data", data),
    ]
}

#[test]
fn at_the_limit_the_library_answers_on_a_1_mib_stack() {
    for (name, build) in shapes() {
        let depth = DEFAULT_MAX_NESTING;
        let got = on_1_mib(move || {
            // Building hashes each component into the set, and the derived `Hash` recurses
            // as deep as the expression: the caller's side, like parsing.
            let o = with_stack_for_depth(depth, || build(depth));
            assert_eq!(owl_dl_core::nesting::nesting_depth(&o), depth, "{name}");
            let a = format!("{X}A");
            let sat = owl_dl_reasoner::is_class_satisfiable(&o, &a).unwrap();
            let consistent = owl_dl_reasoner::is_consistent(&o).unwrap();
            let sub = owl_dl_reasoner::is_subclass_of(&o, &a, &format!("{X}B")).unwrap();
            let c = owl_dl_reasoner::classify(&o).unwrap();
            let unsat = c.unsatisfiable_classes().contains(&a.as_str());
            drop(c);
            // #707's review (F3): writing the encoded ontology back out (`convert_back`, the
            // component-mapped copy, the OFN writer) recurses through the deep expression.
            let (doc, _) = owl_dl_reasoner::nonsimple_encode_ofn(&o, false, false).unwrap();
            assert!(doc.contains("Ontology("), "{name}: {}", doc.len());
            with_stack_for_depth(depth, move || drop(o));
            (sat, consistent, sub, unsat)
        });
        // Conversion keeps only shallow data ranges: the `data` axiom is dropped (a
        // signalled miss, see `dropped`), so `A` reads satisfiable there.
        let want = if name == "data" {
            (true, true, false, false)
        } else {
            (false, true, true, true)
        };
        assert_eq!(got, want, "{name}: (sat, consistent, A ⊑ B, unsat)");
    }
}

/// #707's review (F2): justifications, repairs and diagnosis copy the input's axioms (derived
/// `Clone`, recursive) and rebuild ontologies from them; at the limit they answer on a 1 MiB
/// stack. On the plain chain: the search over a deep axiom is cost, not stack.
#[test]
fn at_the_limit_justify_and_repair_answer_on_a_1_mib_stack() {
    let depth = DEFAULT_MAX_NESTING;
    let got = on_1_mib(move || {
        let o = with_stack_for_depth(depth, || some(depth));
        let q = Entailment::SubClassOf {
            sub: format!("{X}A"),
            sup: format!("{X}B"),
        };
        let one = find_one_justification(&o, &q).unwrap();
        let repairs = owl_dl_reasoner::find_repairs(&o, &q, 2).unwrap();
        let diagnosed = owl_dl_reasoner::diagnose(&o).is_ok();
        let r = (
            one.as_ref().map(|j| j.axioms.len()),
            repairs.entailed,
            repairs.repairs.len(),
            diagnosed,
        );
        // The results hold the input's deep axiom: dropping them recurses as deep.
        with_stack_for_depth(depth, move || drop((one, repairs, o)));
        r
    });
    // `A ⊑ B` needs both axioms (`A ⊑ ∃r…B`, `B ⊑ ⊥`); each alone is a repair.
    assert_eq!(
        got,
        (Some(2), true, 2, true),
        "(justification, entailed, repairs, diagnose)"
    );
}

#[test]
fn past_the_limit_the_library_refuses_on_a_1_mib_stack() {
    for (name, build) in shapes() {
        for depth in [DEFAULT_MAX_NESTING + 2, 50_000] {
            let errs = on_1_mib(move || {
                // Building hashes each component into the set, and the derived `Hash` recurses
                // as deep as the expression: the caller's side, like parsing.
                let o = with_stack_for_depth(depth, || build(depth));
                let a = format!("{X}A");
                let q = Entailment::SubClassOf {
                    sub: a.clone(),
                    sup: format!("{X}B"),
                };
                let disjoint = Entailment::DisjointClasses {
                    a: a.clone(),
                    b: format!("{X}B"),
                };
                // #707's review (F2): the entry points that copy or rebuild the input's
                // axioms (justifications, repairs, laconic weakening, diagnosis, a probed
                // class expression) refuse it before any copy.
                let probe = CE::Class(Build::new_rc().class(a.clone()));
                let errs = [
                    owl_dl_reasoner::is_class_satisfiable(&o, &a).map(|_| ()),
                    owl_dl_reasoner::is_consistent(&o).map(|_| ()),
                    owl_dl_reasoner::classify(&o).map(|_| ()),
                    find_one_justification(&o, &q).map(|_| ()),
                    find_all_justifications(&o, &q, 2).map(|_| ()),
                    owl_dl_reasoner::find_repairs(&o, &q, 2).map(|_| ()),
                    PreparedJustifier::prepare(&o).find_one(&q).map(|_| ()),
                    owl_dl_reasoner::laconic::find_laconic_justification(&o, &q).map(|_| ()),
                    owl_dl_reasoner::diagnose(&o).map(|_| ()),
                    owl_dl_reasoner::class_expression_satisfiable(&o, &probe).map(|_| ()),
                    owl_dl_reasoner::justify::entails(&o, &disjoint).map(|_| ()),
                ]
                .map(|r| match r {
                    Err(ReasonError::Conversion(ConversionError::TooDeep { depth, limit })) => {
                        Some((depth, limit))
                    }
                    _ => None,
                });
                with_stack_for_depth(depth, move || drop(o));
                errs
            });
            let want = Some((depth, DEFAULT_MAX_NESTING));
            assert_eq!(errs, [want; 11], "{name} at {depth}");
        }
    }
}
