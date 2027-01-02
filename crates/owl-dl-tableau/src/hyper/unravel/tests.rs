//! #892: the check on the unravelling of hand-made graphs, and the completion of searched ones.

use super::super::{
    Atom, BlockExitVerdict, DefinedBody, DepSet, DlClause, HNode, HyperEngine, HyperResult,
    OutOfTime, X,
};
use super::{Faults, ValidateIndex};
use owl_dl_core::clause::Var;
use owl_dl_core::ir::{ClassId, Role, RoleId};

const C: ClassId = ClassId::new(0);
const D: ClassId = ClassId::new(1);
const E: ClassId = ClassId::new(2);
const F: ClassId = ClassId::new(3);
/// A nominal.
const N: ClassId = ClassId::new(10);

const R: Role = Role::Named(RoleId::new(0));
const S: Role = Role::Named(RoleId::new(1));
const P: Role = Role::Named(RoleId::new(2));

const Y: Var = 1;
const Z: Var = 2;
const V: Var = 3;
const W: Var = 4;

fn clause(body: &[Atom], head: &[Atom]) -> DlClause {
    DlClause {
        body: body.to_vec(),
        head: head.to_vec(),
    }
}

/// An engine whose graph is given.
struct Graph<'c>(HyperEngine<'c>);

impl<'c> Graph<'c> {
    /// Node 0 is a `C`.
    fn new(clauses: &'c [DlClause]) -> Self {
        let mut e = HyperEngine::new(clauses, C)
            .with_double_blocking()
            .with_nominals(N.index(), 1);
        // The search would not build some of these graphs. The check has to read them anyway.
        e.nominal_guard = false;
        e.nominal_parent_guard = false;
        e.nn_guard = false;
        e.equal_parent_labels = false;
        Self(e)
    }

    fn node(&mut self, labels: &[ClassId]) -> HNode {
        let n = self.0.new_node();
        for &c in labels {
            self.0.add_label(n, c, DepSet::EMPTY);
        }
        n
    }

    fn child(&mut self, parent: HNode, role: Role, labels: &[ClassId]) -> HNode {
        let n = self.node(labels);
        self.0.set_parent(n, parent);
        self.0.nodes[n.index()].parent_role = Some(role);
        let blockers = self.0.block_index.as_mut().expect("double blocking");
        blockers.entry(role).or_default().push(n);
        self.edge(parent, role, n);
        n
    }

    fn edge(&mut self, from: HNode, role: Role, to: HNode) {
        self.0.nodes[from.index()].edges.push((role, to));
        self.0.nodes[to.index()].preds.push((role, from));
    }

    fn faults(&self) -> Result<Faults, bool> {
        let ix = ValidateIndex::build(&self.0);
        self.0.unravelling_faults(&ix, u64::MAX)
    }
}

/// `x0 -R-> x1 -R-> x2`, all `C`, and `x1 -S-> o`. `x2` is blocked by `x1`, so that the model
/// has an endless chain and every node in it but the first has an `S`-edge to the individual
/// `o`. Only the edges to a copy are `P`-edges too.
fn chain_beside_an_individual(clauses: &[DlClause]) -> Graph<'_> {
    let mut g = Graph::new(clauses);
    let x1 = g.child(HNode(0), R, &[C]);
    let o = g.node(&[N]);
    g.edge(x1, S, o);
    let x2 = g.child(x1, R, &[C]);
    g.edge(x1, P, x2);
    g
}

fn holds_in_the_chain(body: &[Atom], head: &[Atom]) -> bool {
    let clauses = [clause(body, head)];
    let g = chain_beside_an_individual(&clauses);
    g.faults().expect("judged").is_empty()
}

/// The role atom for "`v` has an `S`-edge to the individual `X`".
fn at_x(v: Var) -> Atom {
    Atom::Role(S.flip(), X, v)
}

/// The graph has one neighbour of the individual, the model endlessly many.
#[test]
fn a_maximum_at_an_individual_counts_all_copies() {
    let is_o = [Atom::Class(N, X)];
    for most in 0..5 {
        let head = [Atom::AtMost(S.flip(), None, most, X)];
        assert!(!holds_in_the_chain(&is_o, &head), "at most {most}");
    }
    assert!(holds_in_the_chain(
        &is_o,
        &[Atom::AtLeast(S.flip(), None, 2, X)]
    ));
    // Every element of the chain has one edge to the individual and one successor.
    for role in [S, R] {
        assert!(holds_in_the_chain(
            &[Atom::Class(C, X)],
            &[Atom::AtMost(role, None, 1, X)]
        ));
    }
}

/// `Y` and `Z` are both copies. The graph has one node for all of them.
#[test]
fn two_copies_beside_an_individual_are_two_elements() {
    let body = [
        at_x(Y),
        Atom::Role(P.flip(), Y, V),
        at_x(Z),
        Atom::Role(P.flip(), Z, W),
    ];
    assert!(!holds_in_the_chain(&body, &[Atom::Equal(Y, Z)]));
    // Of one and the same element it does hold.
    let same = [Atom::Role(S, X, Y), Atom::Role(S, X, Z)];
    assert!(holds_in_the_chain(&same, &[Atom::Equal(Y, Z)]));
}

/// A role between two elements that the individual connects: it holds for some pairs of copies.
#[test]
fn a_role_between_copies_is_neither_ruled_out_nor_relied_on() {
    let two = [at_x(Y), at_x(Z)];
    let with = |a: Atom| [two[0], two[1], a];
    // A node of the chain and its successor.
    assert!(!holds_in_the_chain(&with(Atom::Role(R, Y, Z)), &[]));
    // Not every two are connected.
    assert!(!holds_in_the_chain(&two, &[Atom::Role(R, Y, Z)]));
    // `x1` has a loop, and so has each copy. That connects no two copies.
    let t = Role::Named(RoleId::new(3));
    let copies = [
        two[0],
        two[1],
        Atom::Role(P.flip(), Y, V),
        Atom::Role(P.flip(), Z, W),
    ];
    let clauses = [clause(&copies, &[Atom::Role(t, Y, Z)])];
    let mut g = chain_beside_an_individual(&clauses);
    g.edge(HNode(1), t, HNode(1));
    assert!(!g.faults().expect("judged").is_empty());
}

/// What only the copy's own edge shows: the blocker has no incoming `P`.
#[test]
fn a_copy_beside_an_individual_has_its_own_parent() {
    let up = [at_x(Y), Atom::Role(P.flip(), Y, Z)];
    assert!(!holds_in_the_chain(&up, &[]));
    // That parent is a node of the chain, and so has an edge to the individual, too.
    assert!(holds_in_the_chain(&up, &[Atom::Exists(S, N, Z)]));
    let higher = [up[0], up[1], Atom::Role(P.flip(), Z, V)];
    assert!(!holds_in_the_chain(&higher, &[]));
    assert!(holds_in_the_chain(
        &[at_x(Y), Atom::Role(P, Y, Z), Atom::Role(P.flip(), Z, V)],
        &[Atom::Class(C, V)]
    ));
}

/// The blocker has two neighbours, its parent and the root. The copy's parent *is* the root,
/// which makes one.
#[test]
fn one_neighbour_reached_in_two_ways_counts_once() {
    for (least, holds) in [(1, true), (2, false)] {
        let clauses = [clause(
            &[Atom::Class(D, X)],
            &[Atom::AtLeast(R.flip(), None, least, X)],
        )];
        let mut g = Graph::new(&clauses);
        let p = g.child(HNode(0), S, &[C]);
        let blocker = g.child(p, R, &[D]);
        g.edge(HNode(0), R, blocker);
        let blocked = g.child(HNode(0), R, &[D]);
        let faults = g.faults().expect("judged");
        assert_eq!(faults.is_empty(), holds, "{least}: {faults:?}");
        if !holds {
            assert_eq!(faults.blocked, [blocked]);
        }
    }
}

/// An individual is one element, so its node stands for no copy.
#[test]
fn a_copy_of_an_individual_is_no_model() {
    for (labels, holds) in [(&[C][..], true), (&[C, N][..], false)] {
        let mut g = Graph::new(&[]);
        let p = g.child(HNode(0), S, &[C]);
        g.child(p, R, labels);
        let copy = g.child(HNode(0), R, &[C]);
        let faults = g.faults().expect("judged");
        assert_eq!(faults.needs_more, !holds, "{labels:?}");
        assert_eq!(faults.is_empty(), holds, "{labels:?}");
        assert_eq!(faults.blocked == [copy], !holds, "{labels:?}");
    }
    // Two nodes for one individual: no answer, which is counted beside a deep body.
    let deep = hidden(&[]);
    let mut g = Graph::new(&deep[2..]);
    g.node(&[N]);
    assert!(g.faults().is_ok());
    g.node(&[N]);
    assert_eq!(g.faults().err(), Some(false));
    let unjudged = || crate::wedge_block_validation().deep_unjudged;
    g.child(HNode(0), R, &[C]);
    g.child(HNode(3), R, &[C]);
    g.0.enable_deep_bodies(OutOfTime::Invalid);
    let before = unjudged();
    g.0.record_block_validation(64);
    assert_eq!(
        g.0.last_block_verdict(),
        Some(BlockExitVerdict::Unvalidatable { truncated: false })
    );
    assert!(unjudged() > before);
}

/// Edges that a merge leaves: between two branches, and between two nodes that are each
/// other's parent.
#[test]
fn a_graph_that_is_no_forest_is_read_too() {
    let clauses = [clause(
        &[Atom::Role(P, X, Y), Atom::Class(E, Y)],
        &[Atom::Class(F, X)],
    )];
    for round in [false, true] {
        for label in [D, E] {
            let mut g = Graph::new(&clauses);
            let y = g.child(HNode(0), R, &[D]);
            let z = if round {
                let z = g.child(y, P, &[label]);
                g.0.nodes[y.index()].parent = Some(z);
                z
            } else {
                let z = g.child(HNode(0), S, &[label]);
                g.edge(y, P, z);
                z
            };
            let faults = g.faults().unwrap_or_else(|_| panic!("{round}: judged"));
            let wanted: &[_] = if label == E { &[(y, F)] } else { &[] };
            assert_eq!(faults.labels, wanted, "{round} {z:?}");
            assert!(!faults.needs_more);
        }
    }
}

/// `C` has an endless chain of `C`s, each with an `S`-successor in `D`, and four steps down the
/// chain that gives `E`. The last nodes of the graph are blocked and do not show it.
fn hidden(rest: &[DlClause]) -> Vec<DlClause> {
    let c = [Atom::Class(C, X)];
    let mut all = vec![
        clause(&c, &[Atom::Exists(R, C, X)]),
        clause(&c, &[Atom::Exists(S, D, X)]),
        clause(
            &[
                Atom::Role(R, X, Y),
                Atom::Role(R, Y, Z),
                Atom::Role(R, Z, V),
                Atom::Role(R, V, W),
                Atom::Role(S, W, W + 1),
                Atom::Class(D, W + 1),
            ],
            &[Atom::Class(E, X)],
        ),
    ];
    all.extend_from_slice(rest);
    all
}

fn engine(clauses: &[DlClause], out_of_time: OutOfTime) -> HyperEngine<'_> {
    let mut e = HyperEngine::new(clauses, C).with_double_blocking();
    e.enable_deep_bodies(out_of_time);
    e
}

/// The labels are added, in two rounds here, and not read as proven.
#[test]
fn a_completed_graph_is_a_model_and_proves_nothing() {
    // `F` follows from an `E` two steps down, which the first round only adds.
    let clauses = hidden(&[clause(
        &[Atom::Role(R, X, Y), Atom::Role(R, Y, Z), Atom::Class(E, Z)],
        &[Atom::Class(F, X)],
    )]);
    let bodies = [DefinedBody {
        name: ClassId::new(5),
        atoms: vec![F],
        exists: vec![(R, F)],
    }];
    let genus = std::collections::HashMap::new();
    let mut e = HyperEngine::new(&clauses, C).with_double_blocking();
    e.enable_block_validation();
    assert_eq!(e.decide(64), HyperResult::Sat);
    assert!(matches!(
        e.last_block_verdict(),
        Some(BlockExitVerdict::Unvalidatable { .. })
    ));
    assert!(!e.root_labels().contains(&F), "nothing hidden");

    let mut e = engine(&clauses, OutOfTime::Invalid);
    assert_eq!(e.decide(64), HyperResult::Sat);
    assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Validated));
    assert!(e.root_labels().contains(&E) && e.root_labels().contains(&F));
    assert_eq!(e.stats().branches_taken, 0);
    let root = e.root_node();
    assert_eq!(e.backfold_derived(root, &bodies, &genus), []);
    // Only the mark keeps it from reading the labels.
    e.completed = false;
    assert_eq!(e.backfold_derived(root, &bodies, &genus), [ClassId::new(5)]);
}

/// `E` leads to a clash. The graph is not a model, and its labels are as before. With nothing to
/// say that `C` is empty, that is all: the second search has to find the clash itself.
#[test]
fn a_graph_that_cannot_be_completed_stays_as_it_was() {
    let clashing = hidden(&[
        clause(&[Atom::Class(E, X)], &[Atom::Class(F, X)]),
        clause(&[Atom::Class(F, X), Atom::Role(R, X, Y)], &[]),
    ]);
    let mut plain = HyperEngine::new(&clashing, C).with_double_blocking();
    assert_eq!(plain.decide(64), HyperResult::Sat);
    let labels = |e: &HyperEngine<'_>| -> Vec<Vec<ClassId>> {
        e.nodes.iter().map(|n| n.labels.clone()).collect()
    };
    let build = || {
        let mut e = engine(&clashing, OutOfTime::Invalid);
        e.enable_invalid_repair(true);
        e
    };
    let mut e = build();
    assert_eq!(e.decide(64), HyperResult::Sat);
    assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Invalid));
    assert_eq!(labels(&e), labels(&plain));
    assert!(!e.completed);
    let (answer, _) = HyperEngine::probe_with_fallback(build, 64, None, None);
    assert_eq!(answer, HyperResult::Unsat);
}

/// The guess clashes, but the class is satisfiable: no answer may come from the clash.
#[test]
fn a_clash_of_a_guess_proves_nothing() {
    // The chain may end in a `G` without an `S`-successor. The search tries the other first.
    let (g, h) = (ClassId::new(6), ClassId::new(7));
    let c = [Atom::Class(C, X)];
    let clauses = [
        clause(&c, &[Atom::Exists(R, C, X)]),
        clause(&c, &[Atom::Class(g, X), Atom::Class(h, X)]),
        clause(&[Atom::Class(g, X)], &[Atom::Exists(S, D, X)]),
        hidden(&[])[2].clone(),
        clause(&[Atom::Class(E, X)], &[Atom::Class(F, X)]),
        clause(&[Atom::Class(F, X), Atom::Role(R, X, Y)], &[]),
    ];
    // Also where the clauses leave something out: before, no model was checked at all.
    for clauses_cover in [true, false] {
        let build = || {
            let mut e = engine(&clauses, OutOfTime::Invalid);
            e.enable_invalid_repair(clauses_cover);
            e
        };
        let mut first = build();
        assert_eq!(first.decide(64), HyperResult::Sat);
        assert_eq!(first.last_block_verdict(), Some(BlockExitVerdict::Invalid));
        let (answer, e) = HyperEngine::probe_with_fallback(build, 64, None, None);
        assert_eq!(answer, HyperResult::Sat);
        assert_eq!(e.last_block_verdict(), Some(BlockExitVerdict::Validated));
    }
}

/// Out of time while labels are added: what that means is the caller's choice.
#[test]
fn a_completion_out_of_time_is_invalid_or_not_judged() {
    let clauses = hidden(&[]);
    let unjudged = BlockExitVerdict::Unvalidatable { truncated: true };
    for (setting, wanted) in [
        (OutOfTime::Invalid, BlockExitVerdict::Invalid),
        (OutOfTime::Unjudged, unjudged),
    ] {
        let mut e = HyperEngine::new(&clauses, C).with_double_blocking();
        assert_eq!(e.decide(64), HyperResult::Sat);
        e.enable_deep_bodies(setting);
        let before = e.root_labels().to_vec();
        let ix = ValidateIndex::build(&e);
        e.deadline = Some(std::time::Instant::now());
        assert_eq!(e.judge_deep_bodies(&ix, 64), wanted);
        assert_eq!(e.root_labels(), before);
        e.deadline = None;
        assert_eq!(e.judge_deep_bodies(&ix, 64), BlockExitVerdict::Validated);
    }
}
