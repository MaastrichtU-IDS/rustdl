//! #699: the library answers a class expression nested up to the limit
//! (`owl_dl_core::nesting::max_nesting`, default 5,000) on a 1 MiB caller stack, and refuses a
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

#[test]
fn past_the_limit_the_library_refuses_on_a_1_mib_stack() {
    for (name, build) in shapes() {
        for depth in [DEFAULT_MAX_NESTING + 2, 50_000] {
            let errs = on_1_mib(move || {
                // Building hashes each component into the set, and the derived `Hash` recurses
                // as deep as the expression: the caller's side, like parsing.
                let o = with_stack_for_depth(depth, || build(depth));
                let a = format!("{X}A");
                let errs = [
                    owl_dl_reasoner::is_class_satisfiable(&o, &a).map(|_| ()),
                    owl_dl_reasoner::is_consistent(&o).map(|_| ()),
                    owl_dl_reasoner::classify(&o).map(|_| ()),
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
            assert_eq!(errs, [want; 3], "{name} at {depth}");
        }
    }
}
