//! #671 PR 1: the `RBox` analysis. Canaries from the #671 design (§2 and §6 of its plan) and the
//! language-equivalence property test (M8).
// Test indices are small (a handful of roles), and the derivation closure reads best with
// single-letter names.
#![allow(clippy::cast_possible_truncation, clippy::many_single_char_names)]

use std::collections::HashSet;
use std::fmt::Write as _;

use proptest::prelude::*;

use super::*;
use crate::convert::convert_ontology;

pub(crate) fn analyse(body: &str) -> (InternalOntology, RBoxAnalysis) {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    let src = format!(
        "Prefix(:=<http://ex/#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://ex/t>\n{body}\n)"
    );
    let mut r = std::io::Cursor::new(src);
    let (onto, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = read_ofn(&mut r, ParserConfiguration::default()).expect("fixture parses");
    let o = convert_ontology(&onto).expect("converts");
    let a = RBoxAnalysis::build(&o);
    (o, a)
}

fn named(o: &InternalOntology, a: &RBoxAnalysis, name: &str) -> Comp {
    let iri = if name.starts_with("http") {
        name.to_string()
    } else {
        format!("http://ex/#{name}")
    };
    let id = o.vocabulary.role_id(&iri).expect("role interned");
    a.components.of(Role::Named(id))
}

fn accepts(a: &RBoxAnalysis, c: Comp, word: &[Comp]) -> bool {
    a.automata[&c].accepts(word, |t, b| a.sub_comp(b, t))
}

#[test]
fn equivalent_inverse_and_symmetric_roles_collapse() {
    let (o, a) = analyse(
        "EquivalentObjectProperties(:a :b) InverseObjectProperties(:p :h) \
         SymmetricObjectProperty(:s) SubObjectPropertyOf(:a :p)",
    );
    assert_eq!(named(&o, &a, "a"), named(&o, &a, "b"));
    assert_eq!(named(&o, &a, "p"), a.components.inverse(named(&o, &a, "h")));
    let s = named(&o, &a, "s");
    assert_eq!(a.components.inverse(s), s);
    assert!(a.regular);
    assert_eq!(a.report().roles, 0);
    assert_eq!(a.report().encodable(), "not_needed");
}

/// Fable's M3: `InverseObjectProperties(part_of, has_part)` with both transitive, and a
/// symmetric transitive role, are regular (`HermiT` accepts both).
#[test]
fn an_inverse_pair_of_transitive_roles_and_a_symmetric_one_are_regular() {
    let (o, a) = analyse(
        "InverseObjectProperties(:part_of :has_part) TransitiveObjectProperty(:part_of) \
         TransitiveObjectProperty(:has_part) SymmetricObjectProperty(:adj) \
         TransitiveObjectProperty(:adj)",
    );
    assert!(a.regular);
    let p = named(&o, &a, "part_of");
    let h = named(&o, &a, "has_part");
    assert!(a.non_simple[p as usize] && a.non_simple[h as usize]);
    assert_eq!(a.report().roles, 3);
    assert_eq!(a.report().encodable(), "yes");
    assert!(accepts(&a, p, &[p]) && accepts(&a, p, &[p, p, p]));
    assert!(!accepts(&a, p, &[h]) && !accepts(&a, p, &[p, h]) && !accepts(&a, p, &[]));
    assert!(accepts(&a, h, &[h, h]));
    let s = named(&o, &a, "adj");
    assert!(accepts(&a, s, &[s, s]));
}

/// Fable's M4 (`lrec3`): `R∘s₁∘s₂ ⊑ R` is decomposed by conversion into legs over an auxiliary
/// role; read as written it is left-recursive and regular.
#[test]
fn a_left_recursive_long_chain_is_read_from_its_source() {
    let (o, a) = analyse("SubObjectPropertyOf(ObjectPropertyChain(:R :s1 :s2) :R)");
    assert!(
        o.vocabulary
            .roles()
            .any(|(_, iri)| iri.starts_with(AUX_ROLE_PREFIX))
    );
    assert!(a.regular, "lrec3 is regular");
    assert_eq!(a.chains.len(), 1);
    assert_eq!(a.chains[0].0.len(), 3);
    let (r, s1, s2) = (named(&o, &a, "R"), named(&o, &a, "s1"), named(&o, &a, "s2"));
    assert!(accepts(&a, r, &[r, s1, s2]) && accepts(&a, r, &[r, s1, s2, s1, s2]));
    assert!(!accepts(&a, r, &[r, s1]) && !accepts(&a, r, &[s1, s2]) && !accepts(&a, r, &[r, s2]));
    assert_eq!(a.report().roles, 1, "the auxiliary role is not counted");
}

#[test]
fn a_cycle_through_chains_is_not_regular() {
    let (_, a) = analyse(
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         SubObjectPropertyOf(ObjectPropertyChain(:t :u) :s)",
    );
    assert!(!a.regular);
    assert_eq!(a.fallback(), Some(Fallback::NonRegular));
    assert!(a.automata.is_empty());
    let (_, a) = analyse("SubObjectPropertyOf(ObjectPropertyChain(:R :s :R) :R)");
    assert!(!a.regular, "R on both ends");
    let (_, a) =
        analyse("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) SubObjectPropertyOf(:t :s)");
    assert!(!a.regular, "s below t by the chain, t below s by inclusion");
}

/// Over-acceptance negatives (M8): each would be a false unsat once encoded.
#[test]
fn shared_wrong_order_and_short_paths_are_not_accepted() {
    // share1: two chains through the same non-simple `s`; shared states would accept r s w.
    let (o, a) = analyse(
        "TransitiveObjectProperty(:s) SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         SubObjectPropertyOf(ObjectPropertyChain(:s :w) :t)",
    );
    let (r, s, w, t) = (
        named(&o, &a, "r"),
        named(&o, &a, "s"),
        named(&o, &a, "w"),
        named(&o, &a, "t"),
    );
    assert!(accepts(&a, t, &[r, s]) && accepts(&a, t, &[r, s, s]) && accepts(&a, t, &[s, w]));
    assert!(!accepts(&a, t, &[r, s, w]), "share1: a cross word");
    assert!(!accepts(&a, t, &[r, w]));
    // wrong_order.
    let (o, a) = analyse("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)");
    let (r, s, t) = (named(&o, &a, "r"), named(&o, &a, "s"), named(&o, &a, "t"));
    assert!(accepts(&a, t, &[r, s]) && !accepts(&a, t, &[s, r]));
    // short_path: one r edge is not a t edge.
    let (o, a) = analyse("SubObjectPropertyOf(ObjectPropertyChain(:r :r) :t)");
    let (r, t) = (named(&o, &a, "r"), named(&o, &a, "t"));
    assert!(accepts(&a, t, &[r, r]) && !accepts(&a, t, &[r]) && !accepts(&a, t, &[r, r, r]));
}

/// m4 (`refl_leg`): `r∘s ⊑ t` with `Reflexive(s)` gives `r` a word of `t`.
#[test]
fn a_reflexive_leg_gives_the_shorter_word() {
    let (o, a) =
        analyse("SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) ReflexiveObjectProperty(:s)");
    let (r, s, t) = (named(&o, &a, "r"), named(&o, &a, "s"), named(&o, &a, "t"));
    assert!(accepts(&a, t, &[r]) && accepts(&a, t, &[r, s]));
    assert!(!accepts(&a, t, &[s]) && !accepts(&a, t, &[]));
    let (o, a) = analyse("TransitiveObjectProperty(:t) ReflexiveObjectProperty(:t)");
    let t = named(&o, &a, "t");
    assert!(
        accepts(&a, t, &[]),
        "a reflexive transitive role accepts the empty word"
    );
}

/// m7 (`top_role`): the universal role is an ordinary named role here (#543).
#[test]
fn a_transitive_sub_role_of_the_universal_role_makes_it_non_simple() {
    let (o, a) =
        analyse("SubObjectPropertyOf(:t owl:topObjectProperty) TransitiveObjectProperty(:t)");
    let top = named(&o, &a, "http://www.w3.org/2002/07/owl#topObjectProperty");
    assert!(a.non_simple[top as usize]);
    let t = named(&o, &a, "t");
    assert!(accepts(&a, top, &[t, t]), "the copy of B_t inside B_top");
}

#[test]
fn non_simple_roles_in_cardinalities_and_role_axioms_are_out_of_profile() {
    for (body, want) in [
        (
            "TransitiveObjectProperty(:t) FunctionalObjectProperty(:t)",
            1,
        ),
        // oop1_alias: q ≡ t⁻.
        (
            "TransitiveObjectProperty(:t) InverseObjectProperties(:q :t) \
             FunctionalObjectProperty(:q)",
            1,
        ),
        (
            "TransitiveObjectProperty(:t) SubClassOf(:A ObjectMaxCardinality(2 :t :B))",
            1,
        ),
        (
            "TransitiveObjectProperty(:t) SubClassOf(:A ObjectMinCardinality(2 :t :B))",
            1,
        ),
        (
            "TransitiveObjectProperty(:t) SubClassOf(:A ObjectMinCardinality(1 :t :B))",
            0,
        ),
        (
            "TransitiveObjectProperty(:t) SubClassOf(:A ObjectHasSelf(:t))",
            1,
        ),
        (
            "TransitiveObjectProperty(:t) DisjointObjectProperties(:t :u)",
            1,
        ),
        (
            "TransitiveObjectProperty(:t) SubClassOf(:A ObjectMaxCardinality(1 :u))",
            0,
        ),
        // ≤ on a super-role of a transitive role.
        (
            "TransitiveObjectProperty(:t) SubObjectPropertyOf(:t :sup) \
             SubClassOf(:A ObjectMaxCardinality(3 :sup))",
            1,
        ),
    ] {
        let (_, a) = analyse(body);
        // Conversion can add a lowering (`Functional(t)` also gives `⊤ ⊑ ≤1 t`), so only zero
        // against non-zero is pinned.
        assert_eq!(
            a.out_of_profile > 0,
            want > 0,
            "{body}: {}",
            a.out_of_profile
        );
        assert_eq!(
            a.fallback() == Some(Fallback::OutOfProfile),
            want > 0,
            "{body}"
        );
    }
}

/// `cap1`: nested chains double the automaton at each level.
#[test]
fn nested_chains_hit_the_state_cap() {
    let body = "TransitiveObjectProperty(:a0) \
                SubObjectPropertyOf(ObjectPropertyChain(:a0 :b0 :a0 :b0) :a1) \
                SubObjectPropertyOf(ObjectPropertyChain(:a1 :b1 :a1 :b1) :a2) \
                SubObjectPropertyOf(ObjectPropertyChain(:a2 :b2 :a2 :b2) :a3)";
    let (o, a) = analyse(body);
    assert!(a.regular && !a.state_cap, "fits the default caps");
    let capped = RBoxAnalysis::build_with_caps(&o, 8, 4096);
    assert!(capped.state_cap);
    assert_eq!(capped.fallback(), Some(Fallback::StateCap));
    let capped = RBoxAnalysis::build_with_caps(&o, 64, 20);
    assert_eq!(capped.fallback(), Some(Fallback::StateCap), "the total cap");
}

/// Fable's #677 review, N2: the encoding uses `B_R` and `B_{R⁻}`, so the total counts both signs.
/// `Transitive(t)` has two 2-state automata (`t` and `t⁻`): 4 in all, so a total cap of 3 is hit
/// (one sign per pair would read 2) and 4 is not.
#[test]
fn the_total_cap_counts_both_signs() {
    let (o, a) = analyse("TransitiveObjectProperty(:t)");
    assert_eq!((a.total_states, a.max_states), (4, 2));
    let capped = RBoxAnalysis::build_with_caps(&o, 64, 3);
    assert_eq!(capped.fallback(), Some(Fallback::StateCap));
    let fits = RBoxAnalysis::build_with_caps(&o, 64, 4);
    assert_eq!(fits.fallback(), None);
    // A role that is its own inverse has one automaton, counted once.
    let (_, a) = analyse("TransitiveObjectProperty(:t) SymmetricObjectProperty(:t)");
    assert_eq!(a.total_states, a.max_states);
}

/// Fable's #677 review, F1 (this test pinned the old skip): a chain whose leg is missing (a
/// sub-ontology) cannot be read back, so nothing is encoded. Before, the role read as simple
/// (`not_needed`) while the engines still materialised the top leg.
#[test]
fn a_chain_with_a_missing_leg_falls_back() {
    let (mut o, a) = analyse("SubObjectPropertyOf(ObjectPropertyChain(:r :s :u) :t)");
    assert_eq!(a.chains.len(), 1);
    assert!(
        !a.aux_chain && a.fallback().is_none(),
        "the whole chain reads back"
    );
    o.axioms.retain(|ax| {
        !matches!(ax, Axiom::SubObjectPropertyOf { sup: Role::Named(id), .. }
            if o.vocabulary.role_iri(*id).starts_with(AUX_ROLE_PREFIX))
    });
    let a = RBoxAnalysis::build(&o);
    assert!(a.chains.is_empty());
    assert_eq!(a.fallback(), Some(Fallback::AuxChain));
    assert_eq!(a.report().encodable(), "aux_chain");
}

/// F2: a user axiom on a role in the auxiliary namespace (`provenance.rs`'s canary shape: a
/// second producer, a sub-role, a use in a concept) falls back. Before, the second producer
/// replaced the first and `p·q·s` was missing from `L(t)` with `encodable=yes`.
#[test]
fn a_user_axiom_on_an_aux_role_falls_back() {
    for extra in [
        "SubObjectPropertyOf(ObjectPropertyChain(:a :b) <urn:rustdl-aux-role:0:1>)",
        "SubObjectPropertyOf(:x <urn:rustdl-aux-role:0:1>)",
        "TransitiveObjectProperty(<urn:rustdl-aux-role:0:1>)",
        "SubClassOf(:A ObjectSomeValuesFrom(<urn:rustdl-aux-role:0:1> :B))",
        "SubObjectPropertyOf(ObjectPropertyChain(<urn:rustdl-aux-role:0:1> :c) :d)",
    ] {
        let (_, a) = analyse(&format!(
            "SubObjectPropertyOf(ObjectPropertyChain(:p :q :s) :t) {extra}"
        ));
        assert_eq!(a.fallback(), Some(Fallback::AuxChain), "{extra}");
    }
    // Control: two long chains, each with its own auxiliary roles, read back.
    let (_, a) = analyse(
        "SubObjectPropertyOf(ObjectPropertyChain(:p :q :s) :t) \
         SubObjectPropertyOf(ObjectPropertyChain(:a :b :c :d) :t)",
    );
    assert_eq!(a.chains.len(), 2);
    assert_eq!(a.fallback(), None);
}

#[test]
fn the_caps_default_to_128_and_4096() {
    if std::env::var_os("RUSTDL_NONSIMPLE_MAX_ROLE_STATES").is_none() {
        assert_eq!(max_role_states(), 128);
    }
    if std::env::var_os("RUSTDL_NONSIMPLE_MAX_STATES").is_none() {
        assert_eq!(max_total_states(), 4096);
    }
}

#[test]
fn the_report_line_names_every_field() {
    let (_, a) = analyse("TransitiveObjectProperty(:t)");
    assert_eq!(
        a.report().to_string(),
        "nonsimple: components=1 roles=1 chains=0 transitive=2 aux_chain=false regular=true \
         states=4 max_role_states=2 out_of_profile=0 state_cap=false encodable=yes"
    );
}

// ---- M8: bounded language equivalence against a derivation closure ----

const MAX_LEN: usize = 4;

/// Every word of length ≤ `MAX_LEN` derivable for each component, by rewriting the `RBox`.
fn reference(a: &RBoxAnalysis, reflexive: &[Comp]) -> Vec<HashSet<Vec<Comp>>> {
    let nc = a.components.len();
    let inv = |c: Comp| a.components.inverse(c);
    let mut w: Vec<HashSet<Vec<Comp>>> =
        (0..nc).map(|c| HashSet::from([vec![c as Comp]])).collect();
    for &c in reflexive {
        w[c as usize].insert(Vec::new());
        w[inv(c) as usize].insert(Vec::new());
    }
    let concat = |sets: &[&HashSet<Vec<Comp>>]| {
        let mut acc: HashSet<Vec<Comp>> = HashSet::from([Vec::new()]);
        for s in sets {
            let mut next = HashSet::new();
            for x in &acc {
                for y in *s {
                    if x.len() + y.len() <= MAX_LEN {
                        let mut z = x.clone();
                        z.extend(y);
                        next.insert(z);
                    }
                }
            }
            acc = next;
        }
        acc
    };
    loop {
        let before: usize = w.iter().map(HashSet::len).sum();
        for c in 0..nc {
            for &d in &a.sups[c] {
                let add: Vec<_> = w[c].iter().cloned().collect();
                w[d as usize].extend(add);
            }
            if a.transitive[c] {
                let add = concat(&[&w[c], &w[c]]);
                w[c].extend(add);
            }
            let add: Vec<Vec<Comp>> = w[c]
                .iter()
                .map(|x| x.iter().rev().map(|&l| inv(l)).collect())
                .collect();
            w[inv(c as Comp) as usize].extend(add);
        }
        for (parts, sup) in &a.chains {
            let sets: Vec<&HashSet<Vec<Comp>>> = parts.iter().map(|&p| &w[p as usize]).collect();
            let add = concat(&sets);
            w[*sup as usize].extend(add);
        }
        if w.iter().map(HashSet::len).sum::<usize>() == before {
            return w;
        }
    }
}

fn all_words(alphabet: &[Comp]) -> Vec<Vec<Comp>> {
    let mut out = vec![Vec::new()];
    let mut layer = vec![Vec::new()];
    for _ in 0..MAX_LEN {
        let mut next = Vec::new();
        for x in &layer {
            for &l in alphabet {
                let mut y: Vec<Comp> = x.clone();
                y.push(l);
                next.push(y);
            }
        }
        out.extend(next.iter().cloned());
        layer = next;
    }
    out
}

#[derive(Clone, Debug)]
pub(crate) enum RAx {
    Sub(u8, bool, u8, bool),
    Inv(u8, u8),
    Equiv(u8, u8),
    Sym(u8),
    Trans(u8),
    Refl(u8),
    Chain(Vec<(u8, bool)>, u8),
}

pub(crate) fn rax(n: u8) -> impl Strategy<Value = RAx> {
    let r = 0..n;
    prop_oneof![
        3 => (r.clone(), any::<bool>(), r.clone(), any::<bool>())
            .prop_map(|(a, x, b, y)| RAx::Sub(a, x, b, y)),
        1 => (r.clone(), r.clone()).prop_map(|(a, b)| RAx::Inv(a, b)),
        1 => (r.clone(), r.clone()).prop_map(|(a, b)| RAx::Equiv(a, b)),
        1 => r.clone().prop_map(RAx::Sym),
        2 => r.clone().prop_map(RAx::Trans),
        1 => r.clone().prop_map(RAx::Refl),
        4 => (prop::collection::vec((r.clone(), any::<bool>()), 2..=3), r)
            .prop_map(|(p, s)| RAx::Chain(p, s)),
    ]
}

pub(crate) fn build_rbox(n: u8, axs: &[RAx]) -> (InternalOntology, Vec<Role>) {
    let mut o = InternalOntology::new();
    let ids: Vec<RoleId> = (0..n)
        .map(|i| o.vocabulary.intern_role(&format!("http://ex/#r{i}")))
        .collect();
    let role = |i: u8, inv: bool| {
        let id = ids[i as usize];
        if inv {
            Role::Inverse(id)
        } else {
            Role::Named(id)
        }
    };
    let mut refl = Vec::new();
    for ax in axs {
        o.axioms.push(match ax {
            RAx::Sub(a, x, b, y) => Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Role(role(*a, *x)),
                sup: role(*b, *y),
            },
            RAx::Inv(a, b) => Axiom::InverseObjectProperties(role(*a, false), role(*b, false)),
            RAx::Equiv(a, b) => {
                Axiom::EquivalentObjectProperties(vec![role(*a, false), role(*b, false)])
            }
            RAx::Sym(a) => Axiom::SymmetricRole(role(*a, false)),
            RAx::Trans(a) => Axiom::TransitiveRole(role(*a, false)),
            RAx::Refl(a) => {
                refl.push(role(*a, false));
                Axiom::ReflexiveRole(role(*a, false))
            }
            RAx::Chain(p, s) => Axiom::SubObjectPropertyOf {
                sub: SubRolePath::Chain(p.iter().map(|&(a, x)| role(a, x)).collect()),
                sup: role(*s, false),
            },
        });
    }
    (o, refl)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    /// M8: on a regular `RBox` every automaton accepts exactly the derivable words of length
    /// ≤ 4, letters read through the hierarchy. Over-acceptance is the false-unsat direction.
    #[test]
    fn automata_accept_exactly_the_derivable_words(
        n in 2u8..=4,
        axs in prop::collection::vec(rax(4), 1..=6),
    ) {
        let axs: Vec<RAx> = axs
            .into_iter()
            .filter(|a| match a {
                RAx::Sub(x, _, y, _) | RAx::Inv(x, y) | RAx::Equiv(x, y) => *x < n && *y < n,
                RAx::Sym(x) | RAx::Trans(x) | RAx::Refl(x) => *x < n,
                RAx::Chain(p, s) => *s < n && p.iter().all(|&(x, _)| x < n),
            })
            .collect();
        let (o, refl) = build_rbox(n, &axs);
        let a = RBoxAnalysis::build_with_caps(&o, 64, 4096);
        prop_assume!(a.regular && !a.state_cap);
        let refl: Vec<Comp> = refl.iter().map(|&r| a.components.of(r)).collect();
        let w = reference(&a, &refl);
        let alphabet: Vec<Comp> = (0..a.components.len() as Comp).collect();
        let words = all_words(&alphabet);
        for (&c, nfa) in &a.automata {
            for word in &words {
                let got = nfa.accepts(word, |t, b| a.sub_comp(b, t));
                let want = w[c as usize].contains(word);
                prop_assert_eq!(
                    got, want,
                    "component {} word {:?} (accepted, derivable); rbox {:?}", c, word, axs
                );
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    /// #674: on a regular `RBox`, every component's minimised automaton accepts the same words
    /// as the plain one, letter for letter; and the per-query retry's automata (minimised, all
    /// counted as read) accept exactly the derivable words of length ≤ 4, as M8 asks of the
    /// plain ones.
    #[test]
    fn minimised_automata_keep_the_language(
        n in 2u8..=4,
        axs in prop::collection::vec(rax(4), 1..=6),
    ) {
        let axs: Vec<RAx> = axs
            .into_iter()
            .filter(|a| match a {
                RAx::Sub(x, _, y, _) | RAx::Inv(x, y) | RAx::Equiv(x, y) => *x < n && *y < n,
                RAx::Sym(x) | RAx::Trans(x) | RAx::Refl(x) => *x < n,
                RAx::Chain(p, s) => *s < n && p.iter().all(|&(x, _)| x < n),
            })
            .collect();
        let (o, refl) = build_rbox(n, &axs);
        let a = RBoxAnalysis::build_with_caps(&o, 64, 4096);
        prop_assume!(a.regular && !a.state_cap);
        for (c, plain, min) in a.plain_and_minimised() {
            // Language only: a minimised automaton can have more states than the plain one
            // (`minimising_can_grow_a_component_but_keeps_its_language`).
            prop_assert!(same_language(&plain, &min), "component {}; rbox {:?}", c, axs);
        }
        let mut m = a.clone();
        let nc = m.components.len();
        let inv: Vec<Comp> = (0..nc).map(|c| m.components.inverse(id(c))).collect();
        m.build_minimised(&inv, &vec![true; nc], &vec![true; nc], 64, 4096);
        prop_assert!(m.minimised && !m.state_cap);
        let refl: Vec<Comp> = refl.iter().map(|&r| m.components.of(r)).collect();
        let w = reference(&m, &refl);
        let alphabet: Vec<Comp> = (0..nc as Comp).collect();
        for (&c, nfa) in &m.automata {
            for word in &all_words(&alphabet) {
                prop_assert_eq!(
                    nfa.accepts(word, |t, b| m.sub_comp(b, t)),
                    w[c as usize].contains(word),
                    "component {} word {:?}; rbox {:?}", c, word, axs
                );
            }
        }
    }
}

/// #674: the retry runs only inside [`per_query_scope`] and only on a `state_cap` fallback. A
/// chain of 40 transitive roles makes the plain automata linear in the chain (the role cap of
/// 8 falls back); minimised, each fits it. Outside the scope the analysis is the plain one.
#[test]
fn the_per_query_scope_retries_a_state_cap_fallback_minimised() {
    let mut body = String::new();
    for i in 0..40 {
        write!(
            body,
            "TransitiveObjectProperty(:h{i}) SubObjectPropertyOf(:h{i} :h{}) ",
            i + 1
        )
        .expect("writing to a String");
    }
    body += "SubClassOf(:A ObjectAllValuesFrom(:h40 :B))";
    let (o, plain) = analyse(&body);
    assert!(
        !plain.state_cap && !plain.minimised,
        "fits the default caps"
    );
    assert!(plain.max_states > 8, "{}", plain.max_states);
    let capped = RBoxAnalysis::build_with_caps(&o, 8, 4096);
    assert_eq!(capped.fallback(), Some(Fallback::StateCap));
    assert!(!per_query_scope_active());
    let retried = {
        let _scope = per_query_scope();
        assert!(per_query_scope_active());
        RBoxAnalysis::build_with_caps(&o, 8, 4096)
    };
    assert!(!per_query_scope_active(), "the guard restores");
    assert_eq!(retried.fallback(), None);
    // `minimised` drives the ` retry=minimised` the `RUSTDL_NONSIMPLE_REPORT` site prints
    // (pinned in `tableau_parent_eq_cli.rs`); the `NonSimpleReport` line itself is unchanged.
    assert!(retried.minimised);
    assert!(
        retried.report().to_string().ends_with(" encodable=yes"),
        "{}",
        retried.report()
    );
    assert!(!capped.minimised);
    assert!(
        capped
            .report()
            .to_string()
            .ends_with(" encodable=state_cap")
    );
    assert!(
        retried.max_states <= 8 && retried.max_states < plain.max_states,
        "{} against {}",
        retried.max_states,
        plain.max_states
    );
    for (&c, nfa) in &retried.automata {
        assert!(same_language(nfa, &plain.automata[&c]), "component {c}");
    }
    // A fit is never retried, in the scope or out of it.
    let _scope = per_query_scope();
    let fits = RBoxAnalysis::build_with_caps(&o, 64, 4096);
    assert!(!fits.minimised);
    assert_eq!(fits.automata, plain.automata);
}

#[test]
fn retry_skips_a_disconnected_chain_even_past_the_construction_bound() {
    let mut body = String::new();
    for i in 0..20 {
        writeln!(
            body,
            "TransitiveObjectProperty(:h{i}) SubObjectPropertyOf(:h{i} :h{})",
            i + 1
        )
        .expect("writing to a String");
    }
    body += "SubClassOf(:A ObjectAllValuesFrom(:h20 :B)) ";
    for i in 0..12 {
        writeln!(
            body,
            "SubObjectPropertyOf(ObjectPropertyChain(:u{i} :u{i}) :u{})",
            i + 1
        )
        .expect("writing to a String");
    }
    let (o, _) = analyse(&body);
    let _scope = per_query_scope();
    assert!(RBoxAnalysis::build_with_caps(&o, 8, 4096).state_cap);
    let scoped = RBoxAnalysis::analyse(&o, 8, 4096, true);
    assert!(scoped.minimised && !scoped.state_cap);
    assert!(scoped.automata.contains_key(&named(&o, &scoped, "h20")));
    assert!(!scoped.automata.contains_key(&named(&o, &scoped, "u12")));
}

/// #674: the retry counts only the components the encoding reads. 40 unused transitive roles
/// pass a total cap of 8; one read role (`∀t.B`) fits it.
#[test]
fn the_per_query_retry_counts_only_read_roles() {
    let mut body =
        String::from("TransitiveObjectProperty(:t) SubClassOf(:A ObjectAllValuesFrom(:t :B)) ");
    for i in 0..40 {
        write!(body, "TransitiveObjectProperty(:u{i}) ").expect("writing to a String");
    }
    let (o, _) = analyse(&body);
    assert_eq!(
        RBoxAnalysis::build_with_caps(&o, 64, 8).fallback(),
        Some(Fallback::StateCap)
    );
    let _scope = per_query_scope();
    let retried = RBoxAnalysis::build_with_caps(&o, 64, 8);
    assert_eq!(retried.fallback(), None);
    assert_eq!(retried.total_states, 4, "t and t⁻, 2 states each");
    let t = named(&o, &retried, "t");
    assert!(retried.automata.contains_key(&t));
    let u = named(&o, &retried, "u0");
    assert!(
        retried.automata.contains_key(&u),
        "unread roles still get an automaton"
    );
}

/// #674 (Codex's review of #791): the unread automata the retry keeps are bounded together, at
/// `unread_state_cap(total_cap)` = 64 × 8 = 512 states here. 128 unused transitive roles hold
/// 512 (each role and its inverse, 2 states each) and the retry succeeds; 129 hold 516 and it
/// falls back as `state_cap`, as without the scope. The read role is the same in both.
#[test]
fn the_per_query_retry_bounds_the_unread_automata() {
    for (unused, fits) in [(128, true), (129, false)] {
        let mut body =
            String::from("TransitiveObjectProperty(:t) SubClassOf(:A ObjectAllValuesFrom(:t :B)) ");
        for i in 0..unused {
            write!(body, "TransitiveObjectProperty(:u{i}) ").expect("writing to a String");
        }
        let (o, _) = analyse(&body);
        let _scope = per_query_scope();
        let retried = RBoxAnalysis::build_with_caps(&o, 64, 8);
        let want = if fits { None } else { Some(Fallback::StateCap) };
        assert_eq!(retried.fallback(), want, "{unused} unused roles");
    }
    // After the behaviour, so a lifted cap fails on the 129 case, not on this line.
    assert_eq!(unread_state_cap(8), 512);
}

/// The property test above only says something on regular `RBoxes` with automata; this pins that
/// its generator reaches them (a test that only ever assumes away proves nothing).
#[test]
fn the_property_generator_reaches_regular_non_simple_rboxes() {
    let (o, _) = build_rbox(
        3,
        &[
            RAx::Trans(0),
            RAx::Chain(vec![(1, false), (0, true)], 2),
            RAx::Sub(0, false, 2, false),
            RAx::Refl(1),
        ],
    );
    let a = RBoxAnalysis::build(&o);
    assert!(a.regular && !a.automata.is_empty());
    let refl: Vec<Comp> = Vec::from([a.components.of(Role::Named(RoleId::new(1)))]);
    let w = reference(&a, &refl);
    let alphabet: Vec<Comp> = (0..a.components.len() as Comp).collect();
    let mut checked = 0;
    for (&c, nfa) in &a.automata {
        for word in all_words(&alphabet) {
            assert_eq!(
                nfa.accepts(&word, |t, b| a.sub_comp(b, t)),
                w[c as usize].contains(&word),
                "{c} {word:?}"
            );
            checked += 1;
        }
    }
    assert!(checked > 100);
}

/// #674: on `ro` (main's analysis falls back on the state cap: 107,607 states unminimised,
/// 13,817 in its largest role) every non-simple component's minimised automaton has the
/// plain one's language, letter for letter.
#[test]
#[ignore = "reads the fetched ontologies/real/ro.ofn (not in CI); ~15 s, the plain automata are large"]
fn ro_minimised_automata_keep_every_language() {
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ontologies/real/ro.ofn");
    let mut r = std::io::BufReader::new(std::fs::File::open(path).expect("ro.ofn fetched"));
    let (onto, _): (
        horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
        _,
    ) = read_ofn(&mut r, ParserConfiguration::default()).expect("ro parses");
    let o = convert_ontology(&onto).expect("converts");
    assert_eq!(RBoxAnalysis::build(&o).fallback(), Some(Fallback::StateCap));
    let a = {
        let _scope = per_query_scope();
        RBoxAnalysis::build(&o)
    };
    assert!(a.minimised && a.fallback().is_none());
    let pairs = a.plain_and_minimised();
    assert!(pairs.len() > 300, "{}", pairs.len());
    for (c, plain, min) in &pairs {
        assert!(same_language(plain, min), "component {c}");
        assert!(
            same_language(min, &a.automata[c]),
            "component {c}: the analysis's own"
        );
    }
}

/// #674: Windows CI's shrunk counterexample to an earlier `minimised ≤ plain` claim in
/// `minimised_automata_keep_the_language` (`h2∘h3 ⊑ h3`, `h3⁻∘h2⁻∘h0 ⊑ h0`). The minimised path
/// builds the inverse component as the reversal of its partner's minimised automaton, whose
/// ε-free form starts on a copy of a looped state: 4 states, as many as the minimal DFA, while
/// the plain path's ε-free NFA reuses that state as its start (3). NFA minimisation is not
/// canonical, so only the language is promised, and it is equal here: letter for letter, and
/// against the derivable words of length ≤ 4 for the retry's automata.
#[test]
fn minimising_can_grow_a_component_but_keeps_its_language() {
    let axs = vec![
        RAx::Chain(vec![(2, false), (3, false)], 3),
        RAx::Chain(vec![(3, true), (2, true), (0, false)], 0),
    ];
    let (o, refl) = build_rbox(4, &axs);
    let a = RBoxAnalysis::build_with_caps(&o, 64, 4096);
    assert!(a.regular && !a.state_cap);
    let pairs = a.plain_and_minimised();
    assert!(!pairs.is_empty());
    for (c, plain, min) in &pairs {
        assert!(same_language(plain, min), "component {c}");
    }
    let mut m = a.clone();
    let nc = m.components.len();
    let inv: Vec<Comp> = (0..nc).map(|c| m.components.inverse(id(c))).collect();
    m.build_minimised(&inv, &vec![true; nc], &vec![true; nc], 64, 4096);
    assert!(m.minimised && !m.state_cap);
    let refl: Vec<Comp> = refl.iter().map(|&r| m.components.of(r)).collect();
    let w = reference(&m, &refl);
    let alphabet: Vec<Comp> = (0..nc as Comp).collect();
    for (&c, nfa) in &m.automata {
        for word in &all_words(&alphabet) {
            assert_eq!(
                nfa.accepts(word, |t, b| m.sub_comp(b, t)),
                w[c as usize].contains(word),
                "component {c} word {word:?}"
            );
        }
    }
}

#[test]
fn encoding_keeps_indirect_signed_inputs_and_skips_disconnected_roles() {
    let (o, full) = analyse(
        "SubObjectPropertyOf(ObjectPropertyChain(:a :b) :pair)
         SubObjectPropertyOf(ObjectPropertyChain(:pair :c) :path)
         InverseObjectProperties(:path :back)
         SubObjectPropertyOf(:back :reader)
         SubClassOf(:A ObjectAllValuesFrom(:reader :B))
         TransitiveObjectProperty(:unused)",
    );
    let scoped = RBoxAnalysis::for_encoding(&o);
    assert_eq!(scoped.fallback(), None);
    assert_eq!(scoped.non_simple, full.non_simple);
    for role in ["pair", "path", "reader"] {
        let c = named(&o, &full, role);
        for sign in [c, full.components.inverse(c)] {
            assert_eq!(scoped.automata[&sign], full.automata[&sign], "{role}");
        }
    }
    let unused = named(&o, &full, "unused");
    for sign in [unused, full.components.inverse(unused)] {
        assert!(full.automata.contains_key(&sign));
        assert!(!scoped.automata.contains_key(&sign));
    }
}

#[test]
fn encoding_preserves_domain_range_and_assertion_readers() {
    let (o, full) = analyse(
        "TransitiveObjectProperty(:d) ObjectPropertyDomain(:d :D)
         TransitiveObjectProperty(:r) ObjectPropertyRange(:r :R)
         TransitiveObjectProperty(:p) ObjectPropertyAssertion(:p :x :y)
         TransitiveObjectProperty(:n) NegativeObjectPropertyAssertion(:n :x :y)",
    );
    let scoped = RBoxAnalysis::for_encoding(&o);
    assert_eq!(scoped.fallback(), None);
    assert_eq!(scoped.automata.len(), 8);
    assert_eq!(scoped.automata, full.automata);
}
