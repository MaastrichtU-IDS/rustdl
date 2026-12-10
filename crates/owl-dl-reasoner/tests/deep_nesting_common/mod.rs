//! #699: the shared fixtures and checks of `deep_nesting.rs` (the default limit) and
//! `deep_nesting_lowered.rs` (`RUSTDL_MAX_NESTING` lowered, so the full matrix stays cheap in a
//! debug build).
//!
//! The ontology is built in code, not parsed: parsing and building run on the caller's stack
//! and are the caller's (the CLI and the Python bindings size the parse). Building inserts
//! each component into a hash set, whose derived `Hash` recurses as deep as the expression,
//! and dropping a deep box chain recurses too, so both run on a grown stack here; only the
//! reasoning runs on the 1 MiB one.
#![allow(dead_code, clippy::unwrap_used)]

use horned_owl::model::{
    Build, ClassExpression as CE, Component, DataRange, MutableOntology, RcStr, SubClassOf,
};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::ConversionError;
use owl_dl_core::nesting::with_stack_for_depth;
use owl_dl_reasoner::ReasonError;
use owl_dl_reasoner::justify::{
    Entailment, PreparedJustifier, find_all_justifications, find_one_justification,
};

pub(crate) const X: &str = "http://ex/#";

/// `A ⊑ ce`, `B ⊑ ⊥`.
pub(crate) fn onto(ce: CE<RcStr>, extra: Vec<Component<RcStr>>) -> SetOntology<RcStr> {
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
pub(crate) fn some(depth: usize) -> SetOntology<RcStr> {
    onto(chain(depth, "B"), vec![])
}

/// `∃r.∃r.…∃r.<X{leaf}>`, `depth` deep.
pub(crate) fn chain(depth: usize, leaf: &str) -> CE<RcStr> {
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
pub(crate) fn twin(depth: usize) -> SetOntology<RcStr> {
    let b = Build::new_rc();
    let other = Component::SubClassOf(SubClassOf {
        sub: CE::Class(b.class(format!("{X}A"))),
        sup: chain(depth, "C"),
    });
    onto(chain(depth, "B"), vec![other])
}

/// The same chain from `¬∀r.¬X`, `∃r.(B ⊔ X)`, `∃r.(C ⊓ X)` and `∃r.X`, `depth` deep.
pub(crate) fn mixed(depth: usize) -> SetOntology<RcStr> {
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
pub(crate) fn data(depth: usize) -> SetOntology<RcStr> {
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
pub(crate) fn on_1_mib<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(1 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

/// A fixture shape: its name and its builder.
pub(crate) type Shape = (&'static str, fn(usize) -> SetOntology<RcStr>);

pub(crate) fn shapes() -> [Shape; 4] {
    [
        ("some", some),
        ("twin", twin),
        ("mixed", mixed),
        ("data", data),
    ]
}

/// `is_class_satisfiable` and `is_consistent` at `depth` on each named shape, on a 1 MiB stack:
/// `A` unsatisfiable, the ontology consistent.
pub(crate) fn sat_and_consistent(names: &[&str], depth: usize) {
    for (name, build) in shapes() {
        if !names.contains(&name) {
            continue;
        }
        let got = on_1_mib(move || {
            let o = with_stack_for_depth(depth, || build(depth));
            let a = format!("{X}A");
            let sat = owl_dl_reasoner::is_class_satisfiable(&o, &a).unwrap();
            let consistent = owl_dl_reasoner::is_consistent(&o).unwrap();
            with_stack_for_depth(depth, move || drop(o));
            (sat, consistent)
        });
        assert_eq!(got, (false, true), "{name} at {depth}: (sat, consistent)");
    }
}

/// Every shape at `depth`, on a 1 MiB stack: sat, consistent, subclass, classify, and
/// writing the encoded ontology back out (#707's review, F3).
pub(crate) fn every_shape_answers(depth: usize) {
    for (name, build) in shapes() {
        let got = on_1_mib(move || {
            let o = with_stack_for_depth(depth, || build(depth));
            assert_eq!(owl_dl_core::nesting::nesting_depth(&o), depth, "{name}");
            let a = format!("{X}A");
            let sat = owl_dl_reasoner::is_class_satisfiable(&o, &a).unwrap();
            let consistent = owl_dl_reasoner::is_consistent(&o).unwrap();
            let sub = owl_dl_reasoner::is_subclass_of(&o, &a, &format!("{X}B")).unwrap();
            let c = owl_dl_reasoner::classify(&o).unwrap();
            let unsat = c.unsatisfiable_classes().contains(&a.as_str());
            drop(c);
            // `convert_back`, the component-mapped copy and the OFN writer recurse through
            // the deep expression.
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
        assert_eq!(
            got, want,
            "{name} at {depth}: (sat, consistent, A ⊑ B, unsat)"
        );
    }
}

/// #707's review (F2): justifications, repairs, diagnosis and a class-expression query copy
/// the input's axioms (derived `Clone`, recursive) and rebuild ontologies from them; at
/// `depth` they answer on a 1 MiB stack. On the plain chain: the search over a deep axiom is
/// cost, not stack.
pub(crate) fn justify_and_repair_answer(depth: usize) {
    let got = on_1_mib(move || {
        let o = with_stack_for_depth(depth, || some(depth));
        let a = format!("{X}A");
        let q = Entailment::SubClassOf {
            sub: a.clone(),
            sup: format!("{X}B"),
        };
        let one = find_one_justification(&o, &q).unwrap();
        let repairs = owl_dl_reasoner::find_repairs(&o, &q, 2).unwrap();
        let diagnosed = owl_dl_reasoner::diagnose(&o).is_ok();
        let probe = CE::Class(Build::new_rc().class(a));
        let probed = owl_dl_reasoner::class_expression_satisfiable(&o, &probe).is_ok();
        let r = (
            one.as_ref().map(|j| j.axioms.len()),
            repairs.entailed,
            repairs.repairs.len(),
            diagnosed,
            probed,
        );
        // The results hold the input's deep axiom: dropping them recurses as deep.
        with_stack_for_depth(depth, move || drop((one, repairs, o)));
        r
    });
    // `A ⊑ B` needs both axioms (`A ⊑ ∃r…B`, `B ⊑ ⊥`); each alone is a repair.
    assert_eq!(
        got,
        (Some(2), true, 2, true, true),
        "at {depth}: (justification, entailed, repairs, diagnose, class-expression query)"
    );
}

/// Every entry point refuses each shape at each of `depths` (all past `limit`) with
/// `TooDeep`, on a 1 MiB stack; the ones that copy or rebuild the input's axioms
/// (justifications, repairs, laconic weakening, diagnosis, a probed class expression, a
/// disjointness entailment) before any copy (#707's review, F2).
pub(crate) fn every_entry_point_refuses(depths: &[usize], limit: usize) {
    for (name, build) in shapes() {
        for &depth in depths {
            let errs = on_1_mib(move || {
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
            assert_eq!(errs, [Some((depth, limit)); 11], "{name} at {depth}");
        }
    }
}
