//! Normalization passes that prepare an ontology for reasoning.
//!
//! Phase 1 of the strategy. This module provides:
//!
//! - [`to_nnf`] — Negation Normal Form, pushing `Not` to atomic positions.
//! - [`nnf_axioms`] — apply NNF to every concept embedded in every axiom of
//!   an ontology, returning a fresh `Vec<Axiom>` with the original axiom
//!   list untouched.
//!
//! Coming next: absorption (binary, role, nominal) and the structural
//! (Tseitin-style) transformation.

use hashbrown::{HashMap, HashSet};

use crate::ConceptPool;
use crate::ir::{ConceptExpr, ConceptId};
use crate::ontology::{Axiom, InternalOntology};

/// Rewrite a concept into Negation Normal Form: every `Not` is pushed down
/// until it wraps an atomic concept (`Atomic`, `Nominal`, or
/// `SelfRestriction`). Pure transformation — the input pool is mutated only
/// by interning the new sub-expressions.
///
/// The standard SROIQ NNF rules:
///
/// | input            | NNF                       |
/// |------------------|---------------------------|
/// | `¬⊤`             | `⊥`                       |
/// | `¬⊥`             | `⊤`                       |
/// | `¬¬C`            | `nnf(C)`                  |
/// | `¬(C ⊓ D)`       | `nnf(¬C) ⊔ nnf(¬D)`       |
/// | `¬(C ⊔ D)`       | `nnf(¬C) ⊓ nnf(¬D)`       |
/// | `¬∃R.C`          | `∀R. nnf(¬C)`             |
/// | `¬∀R.C`          | `∃R. nnf(¬C)`             |
/// | `¬(≥0 R.C)`      | `⊥` (≥0 is satisfied by everything) |
/// | `¬(≥n R.C)`, n≥1 | `≤(n-1) R. nnf(C)`        |
/// | `¬(≤n R.C)`      | `≥(n+1) R. nnf(C)`        |
///
/// In the cardinality cases the inner `C` is *not* negated: the restriction
/// itself is what's flipped. `C` is re-normalized so any deeper negations
/// surface to leaves.
///
/// Each distinct sub-expression is rewritten once per call (#900, see [`NnfMemo`]).
#[must_use]
pub fn to_nnf(cid: ConceptId, pool: &mut ConceptPool) -> ConceptId {
    NnfMemo::default().nnf(cid, pool)
}

/// Compute `nnf(¬C)` given `C` (already assumed NNF or convertible).
/// Exposed for the tableau's choose rule, which needs the NNF
/// complement of a concept when branching on `≤n R.C`.
#[must_use]
pub fn nnf_complement(cid: ConceptId, pool: &mut ConceptPool) -> ConceptId {
    NnfMemo::default().complement(cid, pool)
}

/// The normal forms computed so far, for one [`ConceptPool`] (#900).
///
/// `= n R.C` is stored as `≥n R.C ⊓ ≤n R.C`, which share the interned `C`. The normal form
/// shares it too, but a recursion that does not remember what it has rewritten visits `C`
/// twice per level: `2^d` steps for `d` nested exact cardinalities. The result for a
/// concept never changes, so one memo may serve many calls on the same pool.
#[derive(Default, Debug)]
pub struct NnfMemo {
    /// `C → nnf(C)`, for `C` with operands.
    plain: HashMap<ConceptId, ConceptId>,
    /// `C → nnf(¬C)`, for `C` with operands.
    negated: HashMap<ConceptId, ConceptId>,
    /// Expressions with operands rewritten so far (the cost, for tests).
    #[cfg(test)]
    steps: usize,
}

impl NnfMemo {
    /// [`to_nnf`], remembering every sub-expression.
    #[must_use]
    pub fn nnf(&mut self, cid: ConceptId, pool: &mut ConceptPool) -> ConceptId {
        crate::nesting::deep(|| {
            if is_leaf(pool.get(cid)) {
                return cid;
            }
            if let Some(&done) = self.plain.get(&cid) {
                return done;
            }
            #[cfg(test)]
            {
                self.steps += 1;
            }
            let expr = pool.get(cid).clone();
            let out = match expr {
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => cid,
                ConceptExpr::Not(inner) => self.complement(inner, pool),
                ConceptExpr::And(args) => {
                    let normalized: Vec<ConceptId> =
                        args.iter().map(|&c| self.nnf(c, pool)).collect();
                    pool.and(normalized)
                }
                ConceptExpr::Or(args) => {
                    let normalized: Vec<ConceptId> =
                        args.iter().map(|&c| self.nnf(c, pool)).collect();
                    pool.or(normalized)
                }
                ConceptExpr::Some(role, c) => {
                    let c_nnf = self.nnf(c, pool);
                    pool.some(role, c_nnf)
                }
                ConceptExpr::All(role, c) => {
                    let c_nnf = self.nnf(c, pool);
                    pool.all(role, c_nnf)
                }
                ConceptExpr::Min(n, role, c) => {
                    let c_nnf = self.nnf(c, pool);
                    pool.min(n, role, c_nnf)
                }
                ConceptExpr::Max(n, role, c) => {
                    let c_nnf = self.nnf(c, pool);
                    pool.max(n, role, c_nnf)
                }
            };
            self.plain.insert(cid, out);
            out
        })
    }

    /// [`nnf_complement`] (`nnf(¬C)` given `C`, not its negation), remembering every
    /// sub-expression.
    #[must_use]
    pub fn complement(&mut self, cid: ConceptId, pool: &mut ConceptPool) -> ConceptId {
        crate::nesting::deep(|| {
            match pool.get(cid) {
                ConceptExpr::Top => return pool.bot(),
                ConceptExpr::Bot => return pool.top(),
                expr if is_leaf(expr) => return pool.not(cid),
                _ => {}
            }
            if let Some(&done) = self.negated.get(&cid) {
                return done;
            }
            #[cfg(test)]
            {
                self.steps += 1;
            }
            let expr = pool.get(cid).clone();
            let out = match expr {
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => unreachable!("leaves are handled above"),
                // ¬¬C = nnf(C)
                ConceptExpr::Not(inner) => self.nnf(inner, pool),
                // ¬(C ⊓ D) = nnf(¬C) ⊔ nnf(¬D)
                ConceptExpr::And(args) => {
                    let negated: Vec<ConceptId> =
                        args.iter().map(|&c| self.complement(c, pool)).collect();
                    pool.or(negated)
                }
                // ¬(C ⊔ D) = nnf(¬C) ⊓ nnf(¬D)
                ConceptExpr::Or(args) => {
                    let negated: Vec<ConceptId> =
                        args.iter().map(|&c| self.complement(c, pool)).collect();
                    pool.and(negated)
                }
                // ¬∃R.C = ∀R. nnf(¬C)
                ConceptExpr::Some(role, c) => {
                    let c_neg = self.complement(c, pool);
                    pool.all(role, c_neg)
                }
                // ¬∀R.C = ∃R. nnf(¬C)
                ConceptExpr::All(role, c) => {
                    let c_neg = self.complement(c, pool);
                    pool.some(role, c_neg)
                }
                // ¬(≥0 R.C) = ⊥  (any individual has at least 0 R-successors)
                // ¬(≥n R.C) = ≤(n-1) R. nnf(C),  for n ≥ 1
                ConceptExpr::Min(n, role, c) => {
                    if n == 0 {
                        pool.bot()
                    } else {
                        let c_nnf = self.nnf(c, pool);
                        pool.max(n - 1, role, c_nnf)
                    }
                }
                // ¬(≤n R.C) = ≥(n+1) R. nnf(C)
                ConceptExpr::Max(n, role, c) => {
                    let c_nnf = self.nnf(c, pool);
                    pool.min(n + 1, role, c_nnf)
                }
            };
            self.negated.insert(cid, out);
            out
        })
    }
}

/// An expression without operands, its own normal form.
fn is_leaf(expr: &ConceptExpr) -> bool {
    matches!(
        expr,
        ConceptExpr::Top
            | ConceptExpr::Bot
            | ConceptExpr::Atomic(_)
            | ConceptExpr::Nominal(_)
            | ConceptExpr::SelfRestriction(_)
    )
}

/// Check the NNF invariant: in a properly normalized concept tree, every
/// `Not` directly wraps an `Atomic`, `Nominal`, or `SelfRestriction`.
#[must_use]
pub fn is_nnf(cid: ConceptId, pool: &ConceptPool) -> bool {
    // A debug build runs this for every label the tableau adds, so it does not use
    // `ConceptPool::any_subconcept`: only branching expressions are remembered (#900),
    // because without them a walk has a single path.
    let mut branched: HashSet<ConceptId> = HashSet::new();
    let mut stack = vec![cid];
    while let Some(mut id) = stack.pop() {
        loop {
            match pool.get(id) {
                ConceptExpr::Not(inner) => {
                    if !matches!(
                        pool.get(*inner),
                        ConceptExpr::Atomic(_)
                            | ConceptExpr::Nominal(_)
                            | ConceptExpr::SelfRestriction(_)
                    ) {
                        return false;
                    }
                    break;
                }
                ConceptExpr::And(args) | ConceptExpr::Or(args) => {
                    if branched.insert(id) {
                        stack.extend(args.iter().copied());
                    }
                    break;
                }
                ConceptExpr::Some(_, c)
                | ConceptExpr::All(_, c)
                | ConceptExpr::Min(_, _, c)
                | ConceptExpr::Max(_, _, c) => id = *c,
                ConceptExpr::Top
                | ConceptExpr::Bot
                | ConceptExpr::Atomic(_)
                | ConceptExpr::Nominal(_)
                | ConceptExpr::SelfRestriction(_) => break,
            }
        }
    }
    true
}

/// Apply NNF to every concept embedded in the ontology's axioms, producing
/// a fresh `Vec<Axiom>`. The original `ontology.axioms` is left untouched;
/// only `ontology.concepts` may grow with newly interned sub-expressions.
///
/// The pipeline pattern matches told/definitions: source ontology in,
/// derived view out. Absorption and structural transformation downstream
/// consume the result.
pub fn nnf_axioms(ontology: &mut InternalOntology) -> Vec<Axiom> {
    // Disjoint field access: read `axioms`, mutate `concepts`.
    let axioms = &ontology.axioms;
    let pool = &mut ontology.concepts;
    let mut out = Vec::with_capacity(axioms.len());
    let mut memo = NnfMemo::default();
    for ax in axioms {
        out.push(nnf_axiom(ax, pool, &mut memo));
    }
    out
}

/// Apply NNF to every `ConceptId` field of a single [`Axiom`]. Axioms with
/// no concept fields (role characteristics, `ABox` assertions, declarations,
/// etc.) are returned unchanged.
fn nnf_axiom(ax: &Axiom, pool: &mut ConceptPool, memo: &mut NnfMemo) -> Axiom {
    match ax {
        Axiom::SubClassOf { sub, sup } => Axiom::SubClassOf {
            sub: memo.nnf(*sub, pool),
            sup: memo.nnf(*sup, pool),
        },
        Axiom::EquivalentClasses(ids) => {
            Axiom::EquivalentClasses(ids.iter().map(|&c| memo.nnf(c, pool)).collect())
        }
        Axiom::DisjointClasses(ids) => {
            Axiom::DisjointClasses(ids.iter().map(|&c| memo.nnf(c, pool)).collect())
        }
        Axiom::DisjointUnion { class, members } => Axiom::DisjointUnion {
            class: *class,
            members: members.iter().map(|&c| memo.nnf(c, pool)).collect(),
        },
        Axiom::ObjectPropertyDomain { role, domain } => Axiom::ObjectPropertyDomain {
            role: *role,
            domain: memo.nnf(*domain, pool),
        },
        Axiom::ObjectPropertyRange { role, range } => Axiom::ObjectPropertyRange {
            role: *role,
            range: memo.nnf(*range, pool),
        },
        Axiom::ClassAssertion { class, individual } => Axiom::ClassAssertion {
            class: memo.nnf(*class, pool),
            individual: *individual,
        },
        // All other variants — RBox characteristics, role hierarchies, ABox
        // assertions, declarations — have no embedded ConceptId.
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::{ClassId, IndividualId, Role, RoleId};

    fn pool() -> ConceptPool {
        ConceptPool::new()
    }

    #[test]
    fn nnf_of_atomic_is_identity() {
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        assert_eq!(to_nnf(a, &mut p), a);
    }

    #[test]
    fn nnf_of_not_top_is_bot() {
        let mut p = pool();
        let t = p.top();
        let not_top = p.not(t);
        let nnf = to_nnf(not_top, &mut p);
        assert_eq!(nnf, p.bot());
    }

    #[test]
    fn nnf_of_not_bot_is_top() {
        let mut p = pool();
        let b = p.bot();
        let not_bot = p.not(b);
        let nnf = to_nnf(not_bot, &mut p);
        assert_eq!(nnf, p.top());
    }

    #[test]
    fn nnf_of_double_negation_is_inner() {
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        let not_a = p.not(a);
        let not_not_a = p.not(not_a);
        assert_eq!(to_nnf(not_not_a, &mut p), a);
    }

    /// NNF input comes back as the same id (#403: the tableau's `ABox` seeding
    /// re-normalises every `ClassAssertion` class and relies on this to intern
    /// nothing new for classes that are already NNF).
    #[test]
    fn nnf_of_an_nnf_compound_is_identity() {
        let mut p = pool();
        let role = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let not_b = {
            let b = p.atomic(ClassId::new(1));
            p.not(b)
        };
        let some = p.some(role, not_b);
        let all = p.all(role, a);
        let max = p.max(2, role, a);
        let min = p.min(1, role, not_b);
        let or = p.or([some, max]);
        let compound = p.and([or, all, min, not_b]);
        assert!(is_nnf(compound, &p));
        let len = p.len();
        assert_eq!(to_nnf(compound, &mut p), compound);
        assert_eq!(p.len(), len, "no new concepts interned");
    }

    #[test]
    fn nnf_of_not_atomic_keeps_one_not() {
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        let not_a = p.not(a);
        assert_eq!(to_nnf(not_a, &mut p), not_a);
    }

    #[test]
    fn nnf_pushes_through_and_via_de_morgan() {
        // ¬(A ⊓ B) ≡ ¬A ⊔ ¬B
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        let b = p.atomic(ClassId::new(1));
        let and_ab = p.and([a, b]);
        let not_and = p.not(and_ab);
        let result = to_nnf(not_and, &mut p);
        let na = p.not(a);
        let nb = p.not(b);
        let expected = p.or([na, nb]);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_pushes_through_or_via_de_morgan() {
        // ¬(A ⊔ B) ≡ ¬A ⊓ ¬B
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        let b = p.atomic(ClassId::new(1));
        let or_ab = p.or([a, b]);
        let not_or = p.not(or_ab);
        let result = to_nnf(not_or, &mut p);
        let na = p.not(a);
        let nb = p.not(b);
        let expected = p.and([na, nb]);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_pushes_through_some_to_all_with_negated_inner() {
        // ¬∃R.A ≡ ∀R. ¬A
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let some_a = p.some(r, a);
        let not_some = p.not(some_a);
        let result = to_nnf(not_some, &mut p);
        let na = p.not(a);
        let expected = p.all(r, na);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_pushes_through_all_to_some_with_negated_inner() {
        // ¬∀R.A ≡ ∃R. ¬A
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let all_a = p.all(r, a);
        let not_all = p.not(all_a);
        let result = to_nnf(not_all, &mut p);
        let na = p.not(a);
        let expected = p.some(r, na);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_of_not_min_positive_n_becomes_max_n_minus_one() {
        // ¬(≥3 R.A) ≡ ≤2 R.A     (inner A stays positive)
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let min3 = p.min(3, r, a);
        let not_min3 = p.not(min3);
        let result = to_nnf(not_min3, &mut p);
        let expected = p.max(2, r, a);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_of_not_min_zero_is_bot() {
        // ¬(≥0 R.A) ≡ ⊥
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let min0 = p.min(0, r, a);
        let not_min0 = p.not(min0);
        let result = to_nnf(not_min0, &mut p);
        assert_eq!(result, p.bot());
    }

    #[test]
    fn nnf_of_not_max_becomes_min_n_plus_one() {
        // ¬(≤2 R.A) ≡ ≥3 R.A
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let max2 = p.max(2, r, a);
        let not_max2 = p.not(max2);
        let result = to_nnf(not_max2, &mut p);
        let expected = p.min(3, r, a);
        assert_eq!(result, expected);
    }

    #[test]
    fn nnf_of_not_nominal_keeps_one_not() {
        // ¬{a} stays as Not(Nominal) — there's no equivalent positive form.
        let mut p = pool();
        let n = p.nominal(IndividualId::new(0));
        let not_n = p.not(n);
        assert_eq!(to_nnf(not_n, &mut p), not_n);
    }

    #[test]
    fn nnf_of_not_self_restriction_keeps_one_not() {
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let s = p.self_restriction(r);
        let not_s = p.not(s);
        assert_eq!(to_nnf(not_s, &mut p), not_s);
    }

    #[test]
    fn nested_negation_through_nested_structure() {
        // ¬(A ⊓ ∃R.B) ≡ ¬A ⊔ ∀R.¬B
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let b = p.atomic(ClassId::new(1));
        let some_b = p.some(r, b);
        let conj = p.and([a, some_b]);
        let neg = p.not(conj);
        let result = to_nnf(neg, &mut p);
        let na = p.not(a);
        let nb = p.not(b);
        let all_nb = p.all(r, nb);
        let expected = p.or([na, all_nb]);
        assert_eq!(result, expected);
    }

    #[test]
    fn is_nnf_recognizes_nnf_forms() {
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let a = p.atomic(ClassId::new(0));
        let na = p.not(a);
        let conj = p.and([a, na]);
        assert!(is_nnf(conj, &p));
        let all_na = p.all(r, na);
        assert!(is_nnf(all_na, &p));
    }

    #[test]
    fn is_nnf_rejects_non_atomic_negation() {
        // Not(And(...)) is NOT in NNF.
        let mut p = pool();
        let a = p.atomic(ClassId::new(0));
        let b = p.atomic(ClassId::new(1));
        let conj = p.and([a, b]);
        let neg = p.not(conj);
        assert!(!is_nnf(neg, &p));
    }

    // ── nnf_axioms tests ───────────────────────────────────────────────

    use crate::ontology::{Axiom, InternalOntology};

    fn fresh_ontology() -> InternalOntology {
        let mut o = InternalOntology::new();
        o.vocabulary.intern_class("A");
        o.vocabulary.intern_class("B");
        o.vocabulary.intern_class("C");
        o
    }

    #[test]
    fn nnf_axioms_rewrites_sub_class_of() {
        // SubClassOf(A, Not(And(B, C)))  →  SubClassOf(A, Or(Not(B), Not(C)))
        let mut o = fresh_ontology();
        let a = o.concepts.atomic(ClassId::new(0));
        let b = o.concepts.atomic(ClassId::new(1));
        let c = o.concepts.atomic(ClassId::new(2));
        let and_bc = o.concepts.and([b, c]);
        let not_and = o.concepts.not(and_bc);
        o.axioms.push(Axiom::SubClassOf {
            sub: a,
            sup: not_and,
        });
        let normalized = nnf_axioms(&mut o);
        let Axiom::SubClassOf { sub, sup } = &normalized[0] else {
            panic!()
        };
        assert_eq!(*sub, a);
        let nb = o.concepts.not(b);
        let nc = o.concepts.not(c);
        let expected_sup = o.concepts.or([nb, nc]);
        assert_eq!(*sup, expected_sup);
        assert!(is_nnf(*sup, &o.concepts));
    }

    #[test]
    fn nnf_axioms_leaves_original_axioms_unchanged() {
        // Verify the source list survives unaltered.
        let mut o = fresh_ontology();
        let a = o.concepts.atomic(ClassId::new(0));
        let b = o.concepts.atomic(ClassId::new(1));
        let and_ab = o.concepts.and([a, b]);
        let not_and = o.concepts.not(and_ab);
        o.axioms.push(Axiom::SubClassOf {
            sub: a,
            sup: not_and,
        });
        let original_count = o.axioms.len();
        let _ = nnf_axioms(&mut o);
        assert_eq!(o.axioms.len(), original_count);
        // The original axiom still holds the un-NNF'd super-concept.
        let Axiom::SubClassOf { sup, .. } = &o.axioms[0] else {
            panic!()
        };
        assert_eq!(*sup, not_and);
    }

    #[test]
    fn nnf_axioms_handles_multi_concept_axioms() {
        // EquivalentClasses normalizes every member.
        let mut o = fresh_ontology();
        let a = o.concepts.atomic(ClassId::new(0));
        let b = o.concepts.atomic(ClassId::new(1));
        let not_a = o.concepts.not(a);
        let not_not_a = o.concepts.not(not_a);
        o.axioms.push(Axiom::EquivalentClasses(vec![not_not_a, b]));
        let normalized = nnf_axioms(&mut o);
        let Axiom::EquivalentClasses(ids) = &normalized[0] else {
            panic!()
        };
        // Double-negated A collapses to A in NNF.
        assert_eq!(ids[0], a);
        assert_eq!(ids[1], b);
    }

    #[test]
    fn nnf_axioms_passes_through_role_axioms_unchanged() {
        let mut o = fresh_ontology();
        let r = Role::named(RoleId::new(0));
        o.axioms.push(Axiom::TransitiveRole(r));
        let normalized = nnf_axioms(&mut o);
        assert!(matches!(normalized[0], Axiom::TransitiveRole(_)));
    }

    #[test]
    fn nnf_axioms_normalizes_class_assertion_concept() {
        let mut o = fresh_ontology();
        let i = o.vocabulary.intern_individual("a");
        let a = o.concepts.atomic(ClassId::new(0));
        let not_a = o.concepts.not(a);
        let not_not_a = o.concepts.not(not_a);
        o.axioms.push(Axiom::ClassAssertion {
            class: not_not_a,
            individual: i,
        });
        let normalized = nnf_axioms(&mut o);
        let Axiom::ClassAssertion { class, .. } = normalized[0] else {
            panic!()
        };
        assert_eq!(class, a);
    }

    /// `= 2 r.(= 2 r.( … B))`, `depth` levels, as conversion builds it.
    fn nested_exact(depth: usize, p: &mut ConceptPool) -> ConceptId {
        let r = Role::named(RoleId::new(0));
        (0..depth).fold(p.atomic(ClassId::new(0)), |c, _| {
            let (least, most) = (p.min(2, r, c), p.max(2, r, c));
            p.and([least, most])
        })
    }

    /// #900: both bounds of an exact cardinality hold the same filler; each expression is
    /// rewritten once per polarity, so the steps grow with the depth, not as `2^depth`.
    #[test]
    fn nested_exact_cardinalities_are_normalised_in_linear_steps() {
        for depth in [30, 300] {
            let mut p = pool();
            let c = nested_exact(depth, &mut p);
            let mut memo = NnfMemo::default();
            assert_eq!(memo.nnf(c, &mut p), c, "conversion's form is normal");
            assert_eq!(memo.steps, 3 * depth, "one `⊓`, one `≥`, one `≤` a level");
            let not = memo.complement(c, &mut p);
            assert_eq!(memo.steps, 3 * depth + 3, "only the top level is negated");
            assert_eq!(memo.complement(not, &mut p), c);
            assert!(is_nnf(c, &p) && is_nnf(not, &p));
            assert!(p.len() <= 3 * depth + 5, "{} expressions", p.len());

            // Without the caller's memo: each call has its own.
            assert_eq!(to_nnf(c, &mut p), c);
            assert_eq!(nnf_complement(c, &mut p), not);
        }
    }

    /// The complement of a filler shared by `∃` and `∀` is also taken once.
    #[test]
    fn the_complement_of_a_shared_filler_is_taken_once() {
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let leaf = p.atomic(ClassId::new(0));
        let c = (0..60).fold(leaf, |c, _| {
            let (some, all) = (p.some(r, c), p.all(r, c));
            p.and([some, all])
        });
        let mut memo = NnfMemo::default();
        let not = memo.complement(c, &mut p);
        assert_eq!(memo.steps, 3 * 60, "one `⊓`, one `∃`, one `∀` a level");
        assert!(is_nnf(not, &p));
        assert_eq!(memo.complement(not, &mut p), c);
    }

    /// One memo serves both polarities of the same expression without mixing them up.
    #[test]
    fn a_memo_keeps_the_polarities_apart() {
        let mut p = pool();
        let r = Role::named(RoleId::new(0));
        let c = nested_exact(1, &mut p);
        let some = p.some(r, c);
        let not_some = p.not(some);
        let both = p.or([some, not_some]);
        let mut memo = NnfMemo::default();
        let nnf = memo.nnf(both, &mut p);
        let not_c = nnf_complement(c, &mut p);
        let all = p.all(r, not_c);
        assert_eq!(nnf, p.or([some, all]));
        assert_ne!(some, all);
    }
}
