//! #896: do the wedge's clauses say all the ontology says?
//!
//! Clausification may leave a constraint out: that keeps every `Unsat` sound, but a graph
//! that satisfies the clauses is then a model of a weaker theory. [`gaps`] lists what is
//! left out or only approximated. It is an allow-list: the matches over [`Axiom`] and
//! [`ConceptExpr`] have no wildcard, so a new kind does not compile until it is judged,
//! and the clausifier's own counters stand for whatever it defers.
//!
//! What conversion already dropped is not listed: no engine sees it, and
//! [`InternalOntology::dropped`] reports it.

use crate::clause::ClauseStats;
use crate::ir::{ConceptExpr, ConceptId, Role, RoleId};
use crate::nonsimple::Marker;
use crate::ontology::{Axiom, InternalOntology, SubRolePath};
use std::collections::{BTreeSet, HashSet};

/// What [`gaps`] cannot read off the ontology.
#[allow(clippy::struct_excessive_bools)] // independent facts, each read once
pub struct Clausified<'a> {
    /// What the clausifier was given: the ontology with what was added for the wedge.
    pub given: &'a InternalOntology,
    pub stats: &'a ClauseStats,
    /// [`InternalOntology::complex_disjoint`], or the flag it falls back to.
    pub complex_disjoint: bool,
    /// How role chains and transitivity were lowered.
    pub chains: Marker,
    /// The engine reads the role hierarchy.
    pub hierarchy: bool,
    /// The engine skips disjunctions it takes for tautologies.
    pub skips_disjunctions: bool,
    /// The graph holds the individuals. Without them no node stands for one unless the
    /// `TBox` names one, and the graph can be put beside any model of the `ABox`.
    pub individuals: bool,
}

/// Why a graph satisfying the clauses need not be a model of `o`; empty if it is one.
#[must_use]
pub fn gaps(o: &InternalOntology, wedge: &Clausified<'_>) -> BTreeSet<&'static str> {
    let mut scan = Scan {
        o,
        seen: HashSet::new(),
        ranged: HashSet::new(),
        generated: HashSet::new(),
        gaps: BTreeSet::new(),
    };
    scan.note(wedge.stats.deferred > 0, "deferred clause");
    scan.note(wedge.stats.refused > 0, "refused clause");
    scan.note(
        wedge.stats.complex_disjoint_sites > 0 && !wedge.complex_disjoint,
        "complex disjointness",
    );
    scan.note(!wedge.hierarchy, "role hierarchy not read");
    scan.note(wedge.skips_disjunctions, "skipped disjunctions");
    scan.note(
        o.nonsimple_out_of_profile > 0,
        "counting on a non-simple role",
    );
    let chains = !matches!(wedge.chains, Marker::Applied | Marker::NotNeeded);
    let mut bounds: HashSet<Role> = HashSet::new();
    for ax in &o.axioms {
        scan.axiom(ax, wedge.individuals, chains, &mut bounds);
    }
    scan.data_values();
    scan.functional(wedge.given, bounds);
    scan.gaps
}

struct Scan<'a> {
    o: &'a InternalOntology,
    seen: HashSet<(ConceptId, bool)>,
    /// Properties some axiom reads or restricts the values of by a data range.
    ranged: HashSet<RoleId>,
    /// Roles some axiom asks a successor of.
    generated: HashSet<RoleId>,
    gaps: BTreeSet<&'static str>,
}

impl Scan<'_> {
    fn note(&mut self, gap: bool, why: &'static str) {
        if gap {
            self.gaps.insert(why);
        }
    }

    fn axiom(
        &mut self,
        ax: &Axiom,
        individuals: bool,
        unencoded_chains: bool,
        bounds: &mut HashSet<Role>,
    ) {
        match ax {
            // How the data ranges relate to one another, added by conversion.
            Axiom::SubClassOf { sub, sup } if self.of_keys(*sub) && self.of_keys(*sup) => {}
            Axiom::DisjointClasses(cs) | Axiom::EquivalentClasses(cs)
                if cs.iter().all(|&c| self.of_keys(c)) => {}
            Axiom::SubClassOf { sub, sup } => {
                self.concept(*sub, false);
                self.concept(*sup, true);
            }
            Axiom::EquivalentClasses(cs) | Axiom::DisjointUnion { members: cs, .. } => {
                for &c in cs {
                    self.concept(c, false);
                    self.concept(c, true);
                }
            }
            Axiom::DisjointClasses(cs) => cs.iter().for_each(|&c| self.concept(c, false)),
            Axiom::SubObjectPropertyOf { sub, sup } => {
                self.role(*sup);
                match sub {
                    SubRolePath::Role(r) => self.role(*r),
                    SubRolePath::Chain(rs) => {
                        self.note(unencoded_chains, "role chain not encoded");
                        for &r in rs {
                            self.role(r);
                        }
                    }
                }
            }
            Axiom::TransitiveRole(r) => {
                self.note(unencoded_chains, "role chain not encoded");
                self.role(*r);
            }
            Axiom::EquivalentObjectProperties(rs) | Axiom::DisjointObjectProperties(rs) => {
                for &r in rs {
                    self.role(r);
                }
            }
            Axiom::InverseObjectProperties(r, s) => {
                self.role(*r);
                self.role(*s);
            }
            Axiom::ObjectPropertyDomain { role, domain } => {
                self.role(*role);
                self.concept(*domain, true);
            }
            Axiom::ObjectPropertyRange { role, range } => {
                self.successors(*role, *range, true, false);
            }
            Axiom::SymmetricRole(r) | Axiom::AsymmetricRole(r) | Axiom::IrreflexiveRole(r) => {
                self.role(*r);
            }
            // The self-loops are derived consequences, not edges the engine counts.
            Axiom::ReflexiveRole(_) => self.note(true, "reflexive role"),
            Axiom::FunctionalRole(r) => {
                bounds.insert(*r);
            }
            Axiom::InverseFunctionalRole(r) => {
                bounds.insert(r.flip());
            }
            Axiom::ClassAssertion {
                class,
                individual: _,
            } => {
                if individuals {
                    self.concept(*class, true);
                }
            }
            Axiom::NegativeObjectPropertyAssertion { .. } => {
                self.note(individuals, "negative assertion");
            }
            Axiom::ObjectPropertyAssertion { .. }
            | Axiom::SameIndividual(_)
            | Axiom::DifferentIndividuals(_)
            | Axiom::DeclareClass(_)
            | Axiom::DeclareObjectProperty(_)
            | Axiom::DeclareNamedIndividual(_) => {}
        }
    }

    /// `wanted`: the axiom makes nodes satisfy `c`; otherwise it reads `c` off them.
    fn concept(&mut self, c: ConceptId, wanted: bool) {
        let o = self.o;
        crate::nesting::deep(|| {
            if !self.seen.insert((c, wanted)) {
                return;
            }
            match o.concepts.get(c) {
                // Conversion puts a data range only below a restriction.
                ConceptExpr::Atomic(_) => self.note(self.is_data_key(c), "data range"),
                ConceptExpr::Top | ConceptExpr::Bot => {}
                ConceptExpr::Nominal(_) => self.note(true, "nominal"),
                ConceptExpr::SelfRestriction(r) => self.role(*r),
                ConceptExpr::Not(d) => self.concept(*d, !wanted),
                ConceptExpr::And(ds) | ConceptExpr::Or(ds) => {
                    ds.iter().for_each(|&d| self.concept(d, wanted));
                }
                ConceptExpr::Some(r, d) | ConceptExpr::Min(_, r, d) => {
                    self.successors(*r, *d, wanted, wanted);
                }
                ConceptExpr::Max(_, r, d) => self.successors(*r, *d, !wanted, !wanted),
                ConceptExpr::All(r, d) => self.successors(*r, *d, wanted, !wanted),
            }
        });
    }

    /// A restriction on the `r`-successors in `filler`; `asked`: it can create one.
    ///
    /// Data ranges are atoms to the wedge: it neither counts the values of one, nor splits
    /// it, nor sees that two properties share a value. That cannot matter while no value
    /// is asked for ([`Self::data_values`]).
    fn successors(&mut self, r: Role, filler: ConceptId, wanted: bool, asked: bool) {
        self.role(r);
        if asked {
            self.generated.insert(r.role_id());
        }
        if self.is_data_key(filler) {
            self.ranged.insert(r.role_id());
        } else {
            self.concept(filler, wanted);
        }
    }

    /// Built from data ranges alone.
    fn of_keys(&self, c: ConceptId) -> bool {
        match self.o.concepts.get(c) {
            ConceptExpr::Top | ConceptExpr::Bot => true,
            ConceptExpr::And(ds) | ConceptExpr::Or(ds) => ds.iter().all(|&d| self.is_data_key(d)),
            _ => self.is_data_key(c),
        }
    }

    fn is_data_key(&self, c: ConceptId) -> bool {
        let voc = &self.o.vocabulary;
        matches!(*self.o.concepts.get(c), ConceptExpr::Atomic(a)
            if (a.index() as usize) < voc.num_classes() && crate::is_dkey_iri(voc.class_iri(a)))
    }

    fn role(&mut self, r: Role) {
        use crate::top_bottom_roles as tb;
        let iri = self.o.vocabulary.role_iri(r.role_id());
        // An ordinary role to the engines (#543).
        let top = [tb::OWL_TOP_OBJECT_PROPERTY, tb::OWL_TOP_DATA_PROPERTY];
        self.note(top.contains(&iri), "universal role");
    }

    /// A data range is harmless while nothing asks for a value of its property, or of one
    /// the axioms relate that to.
    fn data_values(&mut self) {
        loop {
            let before = self.ranged.len();
            for ax in &self.o.axioms {
                let related = match ax {
                    Axiom::SubObjectPropertyOf {
                        sub: SubRolePath::Role(r),
                        sup,
                    } => vec![r.role_id(), sup.role_id()],
                    Axiom::EquivalentObjectProperties(rs) => {
                        rs.iter().map(|r| r.role_id()).collect()
                    }
                    _ => continue,
                };
                if related.iter().any(|r| self.ranged.contains(r)) {
                    self.ranged.extend(related);
                }
            }
            if self.ranged.len() == before {
                break;
            }
        }
        self.note(
            self.ranged.iter().any(|r| self.generated.contains(r)),
            "data range",
        );
    }

    /// `Functional(r)` reaches the clauses only as `∃r.⊤ ⊑ ≤1 r`.
    fn functional(&mut self, given: &InternalOntology, mut bounds: HashSet<Role>) {
        if bounds.is_empty() {
            return;
        }
        let pool = &given.concepts;
        for ax in &given.axioms {
            if let Axiom::SubClassOf { sub, sup } = ax
                && let ConceptExpr::Max(1, r, top) = *pool.get(*sup)
                && *pool.get(top) == ConceptExpr::Top
                && *pool.get(*sub) == ConceptExpr::Some(r, top)
            {
                bounds.remove(&r);
            }
        }
        self.note(!bounds.is_empty(), "functional role without its bound");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clause::clausify_with_stats;

    fn gaps_of(body: &str) -> Vec<&'static str> {
        gaps_with(body, |_| {})
    }

    fn convert(body: &str) -> InternalOntology {
        let text = format!(
            "Prefix(:=<http://t/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
             Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<http://t/o>\n{body}\n)"
        );
        let (onto, _): (
            horned_owl::ontology::set::SetOntology<horned_owl::model::RcStr>,
            _,
        ) = horned_owl::io::ofn::reader::read(
            &mut std::io::Cursor::new(text),
            horned_owl::io::ParserConfiguration::default(),
        )
        .expect("parse");
        crate::convert::convert_ontology(&onto).expect("convert")
    }

    fn gaps_with(body: &str, change: impl Fn(&mut Clausified<'_>)) -> Vec<&'static str> {
        gaps_in(&convert(body), change)
    }

    fn gaps_in(o: &InternalOntology, change: impl Fn(&mut Clausified<'_>)) -> Vec<&'static str> {
        let (_, stats) = clausify_with_stats(o);
        let mut wedge = Clausified {
            given: o,
            stats: &stats,
            complex_disjoint: true,
            chains: Marker::NotNeeded,
            hierarchy: true,
            skips_disjunctions: false,
            individuals: false,
        };
        change(&mut wedge);
        gaps(o, &wedge).into_iter().collect()
    }

    const RANGE: &str = "DatatypeRestriction(xsd:integer xsd:minInclusive \"0\"^^xsd:integer \
                         xsd:maxInclusive \"1\"^^xsd:integer)";

    #[test]
    fn what_the_clauses_state_is_no_gap() {
        for body in [
            "SubClassOf(:A ObjectUnionOf(:B ObjectMinCardinality(2 :r ObjectAllValuesFrom(:s :C))))",
            "SubClassOf(:A ObjectMaxCardinality(1 :r ObjectAllValuesFrom(:s :C)))",
            "EquivalentClasses(:A ObjectIntersectionOf(:B ObjectSomeValuesFrom(:r :C)))",
            "SubObjectPropertyOf(:r :s) InverseObjectProperties(:r :q) SymmetricObjectProperty(:s)",
            "FunctionalObjectProperty(:r) SubClassOf(:A ObjectSomeValuesFrom(:r :B))",
            "DisjointUnion(:A :B :C) DisjointClasses(:B ObjectSomeValuesFrom(:r :C))",
            "AsymmetricObjectProperty(:r) IrreflexiveObjectProperty(:s)
             DisjointObjectProperties(:r :s) SubClassOf(:A ObjectHasSelf(:q))",
            // No node of the graph stands for `a`.
            "ClassAssertion(ObjectSomeValuesFrom(:r :B) :a) ObjectPropertyAssertion(:r :a :b)
             NegativeObjectPropertyAssertion(:s :a :b) SubClassOf(:A :B)",
        ] {
            assert_eq!(gaps_of(body), [""; 0], "{body}");
        }
    }

    #[test]
    fn each_gap_is_named() {
        for (body, why) in [
            ("ReflexiveObjectProperty(:r)", "reflexive role"),
            ("SubClassOf(:A ObjectHasValue(:r :a))", "nominal"),
            ("SubClassOf(:A ObjectOneOf(:a :b))", "nominal"),
            (
                "SubClassOf(:A ObjectAllValuesFrom(owl:topObjectProperty :B))",
                "universal role",
            ),
            (
                "SubClassOf(ObjectIntersectionOf(ObjectUnionOf(:a1 :a2 :a3) ObjectUnionOf(:b1 :b2 :b3)
                 ObjectUnionOf(:c1 :c2 :c3) ObjectUnionOf(:d1 :d2 :d3)) :A)",
                "deferred clause",
            ),
        ] {
            assert_eq!(gaps_of(body), [why], "{body}");
        }
    }

    /// The wedge takes a data range for a class name.
    #[test]
    fn a_data_range_matters_once_a_value_is_asked_for() {
        let range = format!("DataPropertyRange(:d {RANGE})");
        let all = format!("SubClassOf(:A DataAllValuesFrom(:d {RANGE}))");
        for quiet in [
            range.clone(),
            all.clone(),
            format!("{range} DataPropertyDomain(:d :A) FunctionalDataProperty(:d)"),
            format!("SubClassOf(DataSomeValuesFrom(:d {RANGE}) :A)"),
            // Ranges that conversion relates to one another.
            format!(
                "{range} SubClassOf(:A DataAllValuesFrom(:d xsd:integer))
                     SubClassOf(:B DataAllValuesFrom(:d xsd:string))"
            ),
            // No range: the values are plentiful.
            "SubClassOf(:A DataMinCardinality(3 :d)) DisjointDataProperties(:d :e)".to_owned(),
            format!("{all} SubClassOf(:A DataMinCardinality(3 :e))"),
        ] {
            assert_eq!(gaps_of(&quiet), [""; 0], "{quiet}");
        }
        for asked in [
            format!("{all} SubClassOf(:A DataMinCardinality(3 :d))"),
            format!("{range} SubClassOf(:A DataMinCardinality(2 :e)) SubDataPropertyOf(:e :d)"),
            // Two steps up.
            format!(
                "{range} SubClassOf(:A DataMinCardinality(2 :c)) SubDataPropertyOf(:c :e)
                 SubDataPropertyOf(:e :d)"
            ),
            // `¬≤2` and `¬∀` ask for values.
            format!("{all} SubClassOf(:A ObjectComplementOf(DataMaxCardinality(2 :d)))"),
            format!("SubClassOf(:A ObjectComplementOf(DataAllValuesFrom(:d {RANGE})))"),
            "SubClassOf(:A DataHasValue(:d \"1\"^^xsd:integer))".to_owned(),
        ] {
            assert_eq!(gaps_of(&asked), ["data range"], "{asked}");
        }
    }

    /// Conversion pushes negations down, but nothing here relies on it.
    #[test]
    fn a_negated_restriction_asks_for_a_value() {
        let mut o = convert(&format!("SubClassOf(:A DataAllValuesFrom(:d {RANGE}))"));
        let (sub, all) = o
            .axioms
            .iter()
            .find_map(|ax| match ax {
                Axiom::SubClassOf { sub, sup } => {
                    matches!(o.concepts.get(*sup), ConceptExpr::All(..)).then_some((*sub, *sup))
                }
                _ => None,
            })
            .expect("the axiom");
        assert_eq!(gaps_in(&o, |_| {}), [""; 0]);
        let sup = o.concepts.not(all);
        o.axioms.push(Axiom::SubClassOf { sub, sup });
        assert_eq!(gaps_in(&o, |_| {}), ["data range"]);
    }

    #[test]
    fn what_the_caller_knows_counts() {
        let b = "SubClassOf(:A ObjectSomeValuesFrom(:r :B))";
        assert_eq!(
            gaps_with(b, |w| w.hierarchy = false),
            ["role hierarchy not read"]
        );
        assert_eq!(
            gaps_with(b, |w| w.skips_disjunctions = true),
            ["skipped disjunctions"]
        );
        for chain in [
            "TransitiveObjectProperty(:r)",
            "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :q)",
        ] {
            assert_eq!(gaps_of(chain), [""; 0], "{chain}");
            for lowering in [
                Marker::Disabled,
                Marker::Fallback(crate::nonsimple::Fallback::StateCap),
            ] {
                assert_eq!(
                    gaps_with(chain, |w| w.chains = lowering),
                    ["role chain not encoded"],
                    "{chain}"
                );
            }
        }
        // `InverseFunctional` is dropped from the clauses where conversion declines it.
        let f = "InverseFunctionalObjectProperty(:r)";
        assert_eq!(gaps_of(f), ["functional role without its bound"]);
        let mut added = InternalOntology::default();
        let r = Role::Named(RoleId::new(0)).flip();
        // Other concepts first: the ids are the given pool's.
        for n in 5..20 {
            let top = added.concepts.top();
            added.concepts.max(n, r, top);
        }
        let top = added.concepts.top();
        let sub = added.concepts.some(r, top);
        let sup = added.concepts.max(1, r, top);
        added.axioms.push(Axiom::SubClassOf { sub, sup });
        let added: &'static InternalOntology = Box::leak(Box::new(added));
        assert_eq!(gaps_with(f, |w| w.given = added), [""; 0]);
        let abox = "NegativeObjectPropertyAssertion(:r :a :b)
                    ClassAssertion(DataHasValue(:d \"1\"^^xsd:integer) :a)";
        assert_eq!(gaps_of(abox), [""; 0]);
        assert_eq!(
            gaps_with(abox, |w| w.individuals = true),
            ["data range", "negative assertion"]
        );
        let refused = |w: &mut Clausified<'_>| w.stats = &ClauseStats { refused: 1, ..ZERO };
        assert_eq!(gaps_with(b, refused), ["refused clause"]);
        let sites = |w: &mut Clausified<'_>| {
            w.stats = &ClauseStats {
                complex_disjoint_sites: 1,
                ..ZERO
            };
        };
        assert_eq!(gaps_with(b, sites), [""; 0]);
        assert_eq!(
            gaps_with(b, |w| {
                sites(w);
                w.complex_disjoint = false;
            }),
            ["complex disjointness"]
        );
    }

    const ZERO: ClauseStats = ClauseStats {
        total: 0,
        horn: 0,
        disjunctive: 0,
        bottom_headed: 0,
        with_exists_head: 0,
        deferred: 0,
        decomposed: 0,
        refused: 0,
        complex_disjoint_sites: 0,
    };

    #[test]
    fn counting_on_a_non_simple_role_is_a_gap() {
        assert_eq!(
            gaps_of("TransitiveObjectProperty(:r) SubClassOf(:A ObjectMaxCardinality(1 :r))"),
            ["counting on a non-simple role"]
        );
    }
}
