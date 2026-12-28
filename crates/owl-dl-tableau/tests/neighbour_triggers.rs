//! #902: a clause that reads a neighbour must be tried again when that neighbour
//! changes, whichever way the edge between them is stored.
//!
//! Each case has a clause rooted at a node `x` that reads a class or an edge elsewhere,
//! and lets that fact arrive last, in a branch taken after the Horn fixpoint. The engine
//! runs with the #137 re-seed net off, so a missing trigger is a wrong `Sat`. Each case
//! has a control that must stay `Sat`.
#![allow(clippy::unwrap_used)]

use owl_dl_core::clause::{Atom, DlClause, X};
use owl_dl_core::ir::{ClassId, Role, RoleId};
use owl_dl_core::role_hierarchy::{RoleHierarchy, RoleHierarchyBuilder};
use owl_dl_tableau::hyper::{AboxSeed, HyperEngine, HyperResult};

const A: u32 = 0;
const M: u32 = 1;
const N: u32 = 2;
const LATE: u32 = 3;
const HIT: u32 = 4;
const P1: u32 = 5;
const P2: u32 = 6;
const D: u32 = 7;
const K: u32 = 8;
/// First nominal class of the seeded cases.
const NOM: u32 = 20;
const R: u32 = 0;
const S: u32 = 1;
const T: u32 = 2;
const V: u32 = 3;

fn cls(i: u32) -> ClassId {
    ClassId::new(i)
}
fn fwd(i: u32) -> Role {
    Role::named(RoleId::new(i))
}
fn inv(i: u32) -> Role {
    Role::inverse(RoleId::new(i))
}
fn at(c: u32, v: u32) -> Atom {
    Atom::Class(cls(c), v)
}
fn rule(body: Vec<Atom>, head: Vec<Atom>) -> DlClause {
    DlClause { body, head }
}
fn exists(from: u32, role: Role, to: u32) -> DlClause {
    rule(vec![at(from, X)], vec![Atom::Exists(role, cls(to), X)])
}
/// `trigger(X)` implies `head`, but only in a branch.
fn late(trigger: u32, head: Atom) -> Vec<DlClause> {
    vec![
        rule(vec![at(trigger, X)], vec![at(P1, X), at(P2, X)]),
        rule(vec![at(P1, X)], vec![head]),
        rule(vec![at(P2, X)], vec![head]),
    ]
}
/// `body` holds at a node labelled `home` only once the late fact is there.
fn clash_at(home: u32, body: Vec<Atom>) -> Vec<DlClause> {
    vec![
        rule(body, vec![at(HIT, X)]),
        rule(vec![at(HIT, X), at(home, X)], vec![]),
    ]
}

fn hierarchy(build: impl Fn(&mut RoleHierarchyBuilder)) -> RoleHierarchy {
    let mut b = RoleHierarchyBuilder::with_roles(4);
    build(&mut b);
    b.build()
}
fn plain() -> RoleHierarchy {
    hierarchy(|_| {})
}

fn check(cl: &[DlClause], h: &RoleHierarchy, want: HyperResult, what: &str) {
    for pin in [false, true] {
        let got = HyperEngine::new(cl, cls(A))
            .with_sub_roles(h.clone())
            .with_incremental_fixpoint()
            .with_reseed_verify(false)
            .with_edge_pin(pin)
            .decide(64);
        assert_eq!(got, want, "{what} (pin={pin})");
    }
}

/// The root `A` has an edge to a witness `M` and gains `LATE` afterwards; a clause at
/// the witness reads `LATE` through `read`.
fn label_at_the_edge_source(edge: Role, read: Role) -> Vec<DlClause> {
    let mut cl = vec![exists(A, edge, M)];
    cl.extend(late(A, at(LATE, X)));
    cl.extend(clash_at(M, vec![Atom::Role(read, X, 1), at(LATE, 1)]));
    cl
}

/// The plain direction: the root reads a class that its witness gains afterwards.
#[test]
fn label_read_at_a_successor() {
    let with = |r| {
        let mut cl = vec![exists(A, fwd(R), M)];
        cl.extend(late(M, at(LATE, X)));
        cl.extend(clash_at(A, vec![Atom::Role(r, X, 1), at(LATE, 1)]));
        cl
    };
    check(&with(fwd(R)), &plain(), HyperResult::Unsat, "r body");
    check(&with(inv(R)), &plain(), HyperResult::Sat, "r⁻ body");
    check(&with(fwd(S)), &plain(), HyperResult::Sat, "s body");
}

#[test]
fn label_read_through_an_inverse_role() {
    let cl = label_at_the_edge_source(fwd(R), inv(R));
    check(&cl, &plain(), HyperResult::Unsat, "r⁻ body");
    let cl = label_at_the_edge_source(fwd(R), fwd(R));
    check(&cl, &plain(), HyperResult::Sat, "r body, wrong direction");
    let cl = label_at_the_edge_source(fwd(R), inv(S));
    check(&cl, &plain(), HyperResult::Sat, "unrelated role");
}

#[test]
fn label_read_through_an_edge_stored_under_an_inverse_role() {
    let cl = label_at_the_edge_source(inv(R), fwd(R));
    check(&cl, &plain(), HyperResult::Unsat, "r⁻ edge, r body");
    let cl = label_at_the_edge_source(inv(R), inv(R));
    check(&cl, &plain(), HyperResult::Sat, "r⁻ edge, r⁻ body");
}

#[test]
fn label_read_through_a_symmetric_role() {
    let cl = label_at_the_edge_source(fwd(R), fwd(R));
    let sym = hierarchy(|b| b.mark_symmetric(RoleId::new(R)));
    check(&cl, &sym, HyperResult::Unsat, "symmetric r");
}

#[test]
fn label_read_through_a_sub_role() {
    // s ⊑ r, body r⁻.
    let sub = hierarchy(|b| b.add_sub_role(RoleId::new(S), RoleId::new(R)));
    let cl = label_at_the_edge_source(fwd(S), inv(R));
    check(&cl, &sub, HyperResult::Unsat, "s ⊑ r, r⁻ body");
    // A symmetric sub-role of a role that is not symmetric.
    let sym_sub = hierarchy(|b| {
        b.mark_symmetric(RoleId::new(S));
        b.add_sub_role(RoleId::new(S), RoleId::new(R));
    });
    let cl = label_at_the_edge_source(fwd(S), fwd(R));
    check(&cl, &sym_sub, HyperResult::Unsat, "symmetric s ⊑ r, r body");
    check(&cl, &sub, HyperResult::Sat, "s ⊑ r, r body");
}

#[test]
fn label_two_edges_away() {
    // A —r→ M, M —s→ N, and N gains LATE.
    let mut cl = vec![exists(A, fwd(R), M), exists(M, fwd(S), N)];
    cl.extend(late(N, at(LATE, X)));
    let body = |r, s| vec![Atom::Role(r, X, 1), Atom::Role(s, 1, 2), at(LATE, 2)];
    let with = |b| [cl.clone(), clash_at(A, b)].concat();
    let hit = with(body(fwd(R), fwd(S)));
    check(&hit, &plain(), HyperResult::Unsat, "r, s");
    let miss = with(body(fwd(S), fwd(R)));
    check(&miss, &plain(), HyperResult::Sat, "s, r");
    // The middle node must carry its own class too.
    let mid = |c| [body(fwd(R), fwd(S)), vec![at(c, 1)]].concat();
    check(
        &with(mid(M)),
        &plain(),
        HyperResult::Unsat,
        "r, s, M between",
    );
    check(&with(mid(D)), &plain(), HyperResult::Sat, "r, s, D between");
}

#[test]
fn label_two_edges_away_against_both_edges() {
    // N reads LATE at the root through s⁻ and r⁻.
    let mut cl = vec![exists(A, fwd(R), M), exists(M, fwd(S), N)];
    cl.extend(late(A, at(LATE, X)));
    let body = |r, s| vec![Atom::Role(s, X, 1), Atom::Role(r, 1, 2), at(LATE, 2)];
    let with = |b| [cl.clone(), clash_at(N, b)].concat();
    let hit = with(body(inv(R), inv(S)));
    check(&hit, &plain(), HyperResult::Unsat, "s⁻, r⁻");
    let miss = with(body(inv(R), fwd(S)));
    check(&miss, &plain(), HyperResult::Sat, "s, r⁻");
}

/// `A —v→ M`, `M —t→ N`; the edge `edge` between the ends of `v` arrives last.
fn late_edge(edge: Role, body: Vec<Atom>) -> Vec<DlClause> {
    let mut cl = vec![exists(A, fwd(V), M), exists(M, fwd(T), N)];
    cl.extend(late(A, at(LATE, X)));
    cl.push(rule(
        vec![at(LATE, X), Atom::Role(fwd(V), X, 1)],
        vec![Atom::Role(edge, X, 1)],
    ));
    cl.extend(clash_at(N, body));
    cl
}

#[test]
fn edge_read_backwards_as_a_second_leg() {
    // N reads t⁻ to M, then s⁻ to the root: the new edge s(root, M) is read from its
    // target, and N is not a predecessor of its source.
    let body = |s| vec![Atom::Role(inv(T), X, 1), Atom::Role(s, 1, 2)];
    let cl = late_edge(fwd(S), body(inv(S)));
    check(&cl, &plain(), HyperResult::Unsat, "s⁻ second leg");
    let cl = late_edge(fwd(S), body(fwd(S)));
    check(&cl, &plain(), HyperResult::Sat, "s second leg");
    // With a class at either end of the new edge.
    let with = |c, v| late_edge(fwd(S), [body(inv(S)), vec![at(c, v)]].concat());
    check(&with(M, 1), &plain(), HyperResult::Unsat, "M(1)");
    check(&with(A, 2), &plain(), HyperResult::Unsat, "A(2)");
    check(&with(A, 1), &plain(), HyperResult::Sat, "A(1)");
    check(&with(M, 2), &plain(), HyperResult::Sat, "M(2)");
}

#[test]
fn edge_read_backwards_under_a_symmetric_or_sub_role() {
    let body = |s| vec![Atom::Role(inv(T), X, 1), Atom::Role(s, 1, 2)];
    let sym = hierarchy(|b| b.mark_symmetric(RoleId::new(S)));
    let cl = late_edge(fwd(S), body(fwd(S)));
    check(&cl, &sym, HyperResult::Unsat, "symmetric s");
    let sub = hierarchy(|b| b.add_sub_role(RoleId::new(S), RoleId::new(R)));
    let cl = late_edge(fwd(S), body(inv(R)));
    check(&cl, &sub, HyperResult::Unsat, "s ⊑ r, r⁻ second leg");
    let cl = late_edge(fwd(S), body(fwd(R)));
    check(&cl, &sub, HyperResult::Sat, "s ⊑ r, r second leg");
}

#[test]
fn edge_that_arrives_at_a_symmetric_first_leg_root() {
    // N —t→ M is only readable because t is symmetric; the new edge is M —s→ root.
    let body = || vec![Atom::Role(fwd(T), X, 1), Atom::Role(fwd(S), 1, 2)];
    let cl = late_edge(inv(S), body());
    let sym = hierarchy(|b| b.mark_symmetric(RoleId::new(T)));
    check(&cl, &sym, HyperResult::Unsat, "symmetric t");
    check(&cl, &plain(), HyperResult::Sat, "t not symmetric");
}

/// Individuals `s0 p1 t2 p3 q4 w5`: `f(q,s) f(q,t)` merges `t` into `s` at once, and
/// `f(w,p1) f(w,p3)` merges `p3` into `p1` in a branch. Then `r(p3,t)` is `r(p1,s)`:
/// the edge moves to `p1` while its stored target is still the merged-away `t`.
fn merged_ends(read: Role) -> HyperResult {
    let f = fwd(V);
    let nom = |i: u32| NOM + i;
    let mut cl = vec![
        rule(vec![at(nom(0), X)], vec![at(K, X)]),
        rule(vec![at(nom(1), X)], vec![at(D, X)]),
        rule(vec![at(nom(4), X)], vec![Atom::AtMost(f, None, 1, X)]),
        rule(
            vec![Atom::Role(read, X, 1), at(D, 1), at(K, X)],
            vec![at(HIT, X)],
        ),
        rule(vec![at(HIT, X)], vec![]),
    ];
    cl.extend(late(nom(5), Atom::AtMost(f, None, 1, X)));
    let seed = AboxSeed {
        num_individuals: 6,
        nominal_base: NOM,
        property_assertions: vec![(4, f, 0), (4, f, 2), (3, fwd(R), 2), (5, f, 1), (5, f, 3)],
        same_pairs: vec![],
    };
    seeded(&cl, &seed)
}

fn seeded(cl: &[DlClause], seed: &AboxSeed) -> HyperResult {
    HyperEngine::new_seeded(cl, seed)
        .with_sub_roles(plain())
        .with_incremental_fixpoint()
        .with_reseed_verify(false)
        .decide(64)
}

#[test]
fn edge_moved_by_a_merge_reaches_the_target_representative() {
    assert_eq!(merged_ends(inv(R)), HyperResult::Unsat);
    assert_eq!(merged_ends(fwd(R)), HyperResult::Sat);
}

/// Individuals `s0 p1 t2 q3 u4`: `t` is merged into `s` as above, so `r(p,t)` is
/// `r(p,s)`. A clause at `s` reads the class that `late_at` gains through `body`.
fn merged_target(late_at: u32, body: Vec<Atom>) -> HyperResult {
    let f = fwd(V);
    let mut cl = vec![
        rule(vec![at(NOM, X)], vec![at(K, X)]),
        rule(vec![at(NOM + 3, X)], vec![Atom::AtMost(f, None, 1, X)]),
        rule(
            [body, vec![at(LATE, late_at_var(late_at)), at(K, X)]].concat(),
            vec![],
        ),
    ];
    cl.extend(late(NOM + late_at, at(LATE, X)));
    let seed = AboxSeed {
        num_individuals: 5,
        nominal_base: NOM,
        property_assertions: vec![(3, f, 0), (3, f, 2), (1, fwd(R), 2), (4, fwd(S), 1)],
        same_pairs: vec![],
    };
    seeded(&cl, &seed)
}
/// `p` is variable 1 of the body and `u` variable 2.
fn late_at_var(individual: u32) -> u32 {
    if individual == 1 { 1 } else { 2 }
}

#[test]
fn label_reaches_the_representative_of_a_merged_target() {
    let near = |r| vec![Atom::Role(r, X, 1)];
    assert_eq!(merged_target(1, near(inv(R))), HyperResult::Unsat);
    assert_eq!(merged_target(1, near(fwd(R))), HyperResult::Sat);
    let deep = |s| vec![Atom::Role(inv(R), X, 1), Atom::Role(s, 1, 2)];
    assert_eq!(merged_target(4, deep(inv(S))), HyperResult::Unsat);
    assert_eq!(merged_target(4, deep(fwd(S))), HyperResult::Sat);
}
