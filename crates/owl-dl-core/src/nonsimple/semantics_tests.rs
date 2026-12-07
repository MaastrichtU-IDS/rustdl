//! #671 PR 1, from Fable's review of #677 (N3): an independent check of the automata against
//! the `RBox`'s meaning, ported from the review harness (`fable677/fable_tests.rs`).
//!
//! Unlike `tests.rs`, it shares nothing with the analysis: each random `RBox` goes through OFN
//! text and `convert_ontology` (so long chains are really decomposed into auxiliary legs), with
//! inverse letters and inverse right sides. The references are:
//! - **non-simple by definition**: a sub-role (signed, mirrored) that is transitive or the
//!   right side of a chain;
//! - **graph semantics**: on a random edge graph, the least model of the `RBox` relates `x` to
//!   `y` by `R` exactly when a walk over the base edges (either direction) from `x` to `y` is
//!   accepted by `B_R`, letters read through the hierarchy. Over-acceptance is the false-unsat
//!   direction, under-acceptance a miss.
#![allow(
    clippy::cast_possible_truncation,
    clippy::many_single_char_names,
    clippy::needless_range_loop
)]

use super::*;
use crate::nonsimple::tests::analyse;

/// xorshift64: a fixed, dependency-free stream, so a failure reproduces from its seed.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn chance(&mut self, pct: usize) -> bool {
        self.below(100) < pct
    }
}

/// A signed role: `2·i` is `rᵢ`, `2·i + 1` is `rᵢ⁻`.
type S = usize;

#[derive(Clone, Debug)]
enum Ax {
    Sub(S, S),
    Equiv(S, S),
    Inv(S, S),
    Sym(S),
    Trans(S),
    Refl(S),
    Chain(Vec<S>, S),
}

fn ope(s: S) -> String {
    if s & 1 == 1 {
        format!("ObjectInverseOf(:r{})", s / 2)
    } else {
        format!(":r{}", s / 2)
    }
}

fn ofn(n: usize, axs: &[Ax]) -> String {
    use std::fmt::Write;
    let mut b = String::new();
    for i in 0..n {
        let _ = writeln!(b, "Declaration(ObjectProperty(:r{i}))");
    }
    for ax in axs {
        let _ = match ax {
            Ax::Sub(a, c) => writeln!(b, "SubObjectPropertyOf({} {})", ope(*a), ope(*c)),
            Ax::Equiv(a, c) => writeln!(b, "EquivalentObjectProperties({} {})", ope(*a), ope(*c)),
            Ax::Inv(a, c) => writeln!(b, "InverseObjectProperties({} {})", ope(*a), ope(*c)),
            Ax::Sym(a) => writeln!(b, "SymmetricObjectProperty({})", ope(*a)),
            Ax::Trans(a) => writeln!(b, "TransitiveObjectProperty({})", ope(*a)),
            Ax::Refl(a) => writeln!(b, "ReflexiveObjectProperty({})", ope(*a)),
            Ax::Chain(p, s) => writeln!(
                b,
                "SubObjectPropertyOf(ObjectPropertyChain({}) {})",
                p.iter().map(|x| ope(*x)).collect::<Vec<_>>().join(" "),
                ope(*s)
            ),
        };
    }
    b
}

/// Productions `rhs → lhs` over signed roles, mirrored.
fn productions(axs: &[Ax]) -> Vec<(Vec<S>, S)> {
    let mut p: Vec<(Vec<S>, S)> = Vec::new();
    for ax in axs {
        match ax {
            Ax::Sub(a, b) => p.push((vec![*a], *b)),
            Ax::Equiv(a, b) => {
                p.push((vec![*a], *b));
                p.push((vec![*b], *a));
            }
            Ax::Inv(a, b) => {
                p.push((vec![*a], *b ^ 1));
                p.push((vec![*b ^ 1], *a));
            }
            Ax::Sym(a) => p.push((vec![*a], *a ^ 1)),
            Ax::Trans(a) => p.push((vec![*a, *a], *a)),
            Ax::Refl(a) => p.push((vec![], *a)),
            Ax::Chain(ps, s) => p.push((ps.clone(), *s)),
        }
    }
    let mirrored: Vec<(Vec<S>, S)> = p
        .iter()
        .map(|(r, l)| (r.iter().rev().map(|x| x ^ 1).collect(), l ^ 1))
        .collect();
    p.extend(mirrored);
    p
}

/// The least model over a graph: `e[u][v]` is a bitmask of signed roles; `R(u,v)` gives
/// `R⁻(v,u)`.
fn saturate(e: &mut [Vec<u32>], prods: &[(Vec<S>, S)]) {
    let n = e.len();
    loop {
        let mut changed = false;
        for u in 0..n {
            for v in 0..n {
                let m = e[u][v];
                let mut f = 0u32;
                for b in 0..32 {
                    if m >> b & 1 == 1 {
                        f |= 1 << (b ^ 1);
                    }
                }
                if e[v][u] | f != e[v][u] {
                    e[v][u] |= f;
                    changed = true;
                }
            }
        }
        for (rhs, lhs) in prods {
            for u in 0..n {
                let mut cur = vec![false; n];
                cur[u] = true;
                for &l in rhs {
                    let mut nx = vec![false; n];
                    for x in 0..n {
                        if cur[x] {
                            for y in 0..n {
                                if e[x][y] >> l & 1 == 1 {
                                    nx[y] = true;
                                }
                            }
                        }
                    }
                    cur = nx;
                }
                for v in 0..n {
                    if cur[v] && e[u][v] >> lhs & 1 == 0 {
                        e[u][v] |= 1 << lhs;
                        changed = true;
                    }
                }
            }
        }
        if !changed {
            return;
        }
    }
}

fn gen_rbox(rng: &mut Rng, n: usize) -> Vec<Ax> {
    let k = 1 + rng.below(7);
    let sg = |rng: &mut Rng, i: usize, pinv: usize| 2 * i + usize::from(rng.chance(pinv));
    let mut axs = Vec::new();
    for _ in 0..k {
        let a = rng.below(n);
        let b = rng.below(n);
        let (lo, hi) = (a.min(b), a.max(b));
        match rng.below(16) {
            0..=2 => {
                let (x, y) = if rng.chance(85) { (lo, hi) } else { (hi, lo) };
                axs.push(Ax::Sub(sg(rng, x, 25), sg(rng, y, 25)));
            }
            3 => axs.push(Ax::Equiv(sg(rng, a, 25), sg(rng, b, 25))),
            4 => axs.push(Ax::Inv(2 * a, 2 * b)),
            5 => axs.push(Ax::Sym(sg(rng, a, 10))),
            6..=7 => axs.push(Ax::Trans(sg(rng, a, 15))),
            8 => axs.push(Ax::Refl(sg(rng, a, 15))),
            _ => {
                let sup = if rng.chance(70) { hi.max(1) } else { a }.min(n - 1);
                let s = sg(rng, sup, 15);
                let len = 2 + rng.below(3);
                let mut parts: Vec<S> = (0..len)
                    .map(|_| {
                        let i = if rng.chance(88) && sup > 0 {
                            rng.below(sup)
                        } else {
                            rng.below(n)
                        };
                        sg(rng, i, 30)
                    })
                    .collect();
                match rng.below(10) {
                    0..=1 => parts[0] = s,
                    2..=3 => parts[len - 1] = s,
                    4 if rng.chance(20) => parts[0] = s ^ 1,
                    _ => {}
                }
                axs.push(Ax::Chain(parts, s));
            }
        }
    }
    axs
}

/// Non-simple by definition: a sub-role (reflexive closure, signed, mirrored) that is
/// transitive or the right side of a chain of length ≥ 2.
fn def_non_simple(n: usize, axs: &[Ax]) -> Vec<bool> {
    let m = 2 * n;
    let mut h = vec![vec![false; m]; m];
    for i in 0..m {
        h[i][i] = true;
    }
    let mut seed = vec![false; m];
    for (rhs, lhs) in productions(axs) {
        if rhs.len() == 1 {
            h[rhs[0]][lhs] = true;
        } else if rhs.len() >= 2 {
            seed[lhs] = true;
        }
    }
    for k in 0..m {
        for i in 0..m {
            for j in 0..m {
                if h[i][k] && h[k][j] {
                    h[i][j] = true;
                }
            }
        }
    }
    (0..m).map(|r| (0..m).any(|s| seed[s] && h[s][r])).collect()
}

fn role_of(o: &InternalOntology, s: S) -> Role {
    let id = o
        .vocabulary
        .role_id(&format!("http://ex/#r{}", s / 2))
        .expect("role interned");
    if s & 1 == 1 {
        Role::Inverse(id)
    } else {
        Role::Named(id)
    }
}

#[derive(Default, Debug)]
struct Tally {
    cases: usize,
    with_automata: usize,
    graph_checks: usize,
    graph_pos: usize,
    failures: Vec<String>,
}

fn check_one(rng: &mut Rng, n: usize, axs: &[Ax], t: &mut Tally) {
    let body = ofn(n, axs);
    let (o, a) = analyse(&body);
    t.cases += 1;
    let comp: Vec<Comp> = (0..2 * n)
        .map(|s| a.components.of(role_of(&o, s)))
        .collect();
    let dns = def_non_simple(n, axs);
    for s in 0..2 * n {
        if a.non_simple[comp[s] as usize] != dns[s] {
            t.failures
                .push(format!("non-simple {}: {}\n{body}", ope(s), dns[s]));
        }
    }
    if a.fallback().is_some() {
        return;
    }
    let targets: Vec<S> = (0..2 * n).filter(|&s| dns[s]).collect();
    if targets.iter().any(|&s| !a.automata.contains_key(&comp[s])) {
        t.failures.push(format!("missing automaton\n{body}"));
        return;
    }
    if targets.is_empty() {
        return;
    }
    t.with_automata += 1;
    let prods = productions(axs);
    let letters: Vec<S> = {
        let mut v: Vec<S> = prods
            .iter()
            .flat_map(|(r, l)| r.iter().copied().chain([*l]))
            .collect();
        v.sort_unstable();
        v.dedup();
        if v.is_empty() {
            (0..2 * n).collect()
        } else {
            v
        }
    };
    for _ in 0..12 {
        let nodes = 2 + rng.below(4);
        let m = 1 + rng.below(6);
        let base: Vec<(usize, S, usize)> = (0..m)
            .map(|_| {
                (
                    rng.below(nodes),
                    letters[rng.below(letters.len())],
                    rng.below(nodes),
                )
            })
            .collect();
        let mut e = vec![vec![0u32; nodes]; nodes];
        for &(u, l, v) in &base {
            e[u][v] |= 1 << l;
        }
        saturate(&mut e, &prods);
        for &s in &targets {
            let nfa = &a.automata[&comp[s]];
            let q = nfa.num_states as usize;
            for x in 0..nodes {
                let mut seen = vec![false; nodes * q];
                let mut stack = vec![(x, nfa.initial as usize)];
                seen[x * q + nfa.initial as usize] = true;
                while let Some((u, p)) = stack.pop() {
                    for &(bu, l, bv) in &base {
                        for (from, letter, to) in [(bu, l, bv), (bv, l ^ 1, bu)] {
                            if from != u {
                                continue;
                            }
                            for &(tp, ta, tq) in &nfa.transitions {
                                if tp as usize == p && a.sub_comp(comp[letter], ta) {
                                    let k = to * q + tq as usize;
                                    if !seen[k] {
                                        seen[k] = true;
                                        stack.push((to, tq as usize));
                                    }
                                }
                            }
                        }
                    }
                }
                for y in 0..nodes {
                    let got = (0..q).any(|p| seen[y * q + p] && nfa.finals[p]);
                    let want = e[x][y] >> s & 1 == 1;
                    t.graph_checks += 1;
                    t.graph_pos += usize::from(want);
                    if got != want {
                        t.failures.push(format!(
                            "role {} from {x} to {y}: automaton {got}, model {want}; edges {:?}\n{body}",
                            ope(s),
                            base.iter()
                                .map(|(u, l, v)| format!("{u}-{}->{v}", ope(*l)))
                                .collect::<Vec<_>>()
                        ));
                    }
                }
            }
        }
    }
}

/// N3: 600 random `RBoxes` over 2–4 roles, each with 12 random graphs, seed 1. Fable ran
/// 7,500 over three seeds (1.99M checks, none failing) in the review.
#[test]
fn automata_agree_with_the_least_model_on_random_graphs() {
    let mut rng = Rng(0x9E37_79B9_7F4A_7C15 | 1);
    let mut t = Tally::default();
    for _ in 0..600 {
        let n = 2 + rng.below(3);
        let axs = gen_rbox(&mut rng, n);
        check_one(&mut rng, n, &axs, &mut t);
        if t.failures.len() >= 5 {
            break;
        }
    }
    assert!(
        t.failures.is_empty(),
        "{} failures, first:\n{}",
        t.failures.len(),
        t.failures.join("\n----\n")
    );
    // The check is only as good as its reach.
    assert!(t.with_automata >= 200, "{t:?}");
    assert!(t.graph_pos >= 20_000, "{t:?}");
}
