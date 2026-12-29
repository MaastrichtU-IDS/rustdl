//! #915: which nodes of a model are data values.
//!
//! Conversion lowers a data property to a role and a data range to a `DKey` class, so in
//! the IR a literal looks like an individual. It is not one: the Direct Semantics of OWL 2
//! interprets classes and object properties over the object domain and data ranges over the
//! data domain, and the two are disjoint. `⊤` of an axiom is `owl:Thing`, the object
//! domain. An engine that puts `⊤ ⊑ {a}` on the values of a data property makes all of
//! them the individual `a`, and `x` with the values 0 and 1 clashes.
//!
//! A **value node** is the target of an edge an engine makes for a data property
//! ([`ValueSort::is_value`]). The rule for every engine:
//!
//! - an axiom about `owl:Thing` (`⊤ ⊑ φ`, however it was written: a named class equal to
//!   `owl:Thing`, `¬A ⊑ B`, a reflexive, irreflexive or functional role, a folded universal
//!   role) does not apply to a value node;
//! - everything that speaks of the values themselves does: the range of the data property,
//!   `∀d.K`, `≤n d.K`, and the axioms between `DKey` classes.
//!
//! Nothing else puts an individual-only constraint on a value node. An absorbed rule needs
//! a class or nominal on the node, or an object-property edge, and with the first point a
//! value node gets neither: its labels start as a data range and only `DKey` axioms add to
//! them. So it has no nominal (it never merges with an individual), no object restriction
//! (it generates nothing), and no key applies to it.
//!
//! No clash is lost: an axiom about `owl:Thing` still applies to every individual, the
//! source of the data edge included, and it says nothing about literals.

use std::collections::HashSet;

use crate::ConceptPool;
use crate::ir::{ClassId, ConceptExpr, ConceptId, Role, RoleId};
use crate::vocab::Vocabulary;

/// The data properties and data ranges of an ontology, by their ids in the IR.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct ValueSort {
    /// Roles that are data properties and nothing else.
    data: HashSet<RoleId>,
    /// Roles used as a data property and as an object property. OWL 2 DL forbids it, and
    /// the IR cannot tell the two apart, so the filler decides.
    shared: HashSet<RoleId>,
    /// The `DKey` classes.
    keys: HashSet<ClassId>,
}

impl ValueSort {
    /// `data` and `object`: the IRIs the source uses as data and as object properties.
    #[must_use]
    pub fn new<'a>(
        vocabulary: &Vocabulary,
        data: impl IntoIterator<Item = &'a str>,
        is_object: impl Fn(&str) -> bool,
    ) -> Self {
        let mut sort = Self::default();
        for iri in data {
            if let Some(role) = vocabulary.role_id(iri) {
                if is_object(iri) {
                    sort.shared.insert(role);
                } else {
                    sort.data.insert(role);
                }
            }
        }
        if !sort.is_empty() {
            sort.keys = vocabulary
                .classes()
                .filter(|(_, iri)| crate::is_dkey_iri(iri))
                .map(|(id, _)| id)
                .collect();
        }
        sort
    }

    /// The same sorts under the ids of `to`, for a copy of part of the ontology of `from`.
    #[must_use]
    pub fn renamed(&self, from: &Vocabulary, to: &Vocabulary) -> Self {
        let roles = |ids: &HashSet<RoleId>| -> HashSet<RoleId> {
            let ids = ids.iter();
            ids.filter_map(|&r| to.role_id(from.role_iri(r))).collect()
        };
        let keys = self.keys.iter();
        Self {
            data: roles(&self.data),
            shared: roles(&self.shared),
            keys: keys
                .filter_map(|&c| to.class_id(from.class_iri(c)))
                .collect(),
        }
    }

    /// Whether the ontology uses no data property.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.data.is_empty() && self.shared.is_empty()
    }

    /// Whether a node made for a `role` edge is a data value. `range` tells, for a role that
    /// is a data and an object property, whether the node carries a data range.
    #[must_use]
    pub fn is_value(&self, role: Role, range: impl FnOnce(&Self) -> bool) -> bool {
        !role.is_inverse()
            && (self.data.contains(&role.role_id())
                || (self.shared.contains(&role.role_id()) && range(self)))
    }

    /// Whether `class` stands for a data range.
    #[must_use]
    pub fn is_key(&self, class: ClassId) -> bool {
        self.keys.contains(&class)
    }

    /// Whether `c` tests a data range on the node itself, not on a neighbour.
    #[must_use]
    pub fn tests_range(&self, c: ConceptId, pool: &ConceptPool) -> bool {
        if self.keys.is_empty() {
            return false;
        }
        match pool.get(c) {
            ConceptExpr::Atomic(class) => self.is_key(*class),
            ConceptExpr::Not(inner) => self.tests_range(*inner, pool),
            ConceptExpr::And(args) | ConceptExpr::Or(args) => {
                args.iter().any(|&a| self.tests_range(a, pool))
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_that_is_both_kinds_goes_by_its_filler() {
        let mut v = Vocabulary::new();
        let (d, both, r) = (
            v.intern_role("d"),
            v.intern_role("both"),
            v.intern_role("r"),
        );
        let key = v.intern_class(&format!("{}int:0:0", crate::DKEY_IRI_PREFIX));
        let a = v.intern_class("A");
        let sort = ValueSort::new(&v, ["d", "both", "unused"], |iri| iri == "both");
        let is = |role: RoleId, class| sort.is_value(Role::named(role), |s| s.is_key(class));
        assert!(is(d, a) && is(d, key));
        assert!(is(both, key) && !is(both, a));
        assert!(!is(r, key));
        assert!(!sort.is_value(Role::inverse(d), |_| true));

        let mut pool = ConceptPool::new();
        let (key, a) = (pool.atomic(key), pool.atomic(a));
        let no_key = pool.not(key);
        let either = pool.or([a, no_key]);
        let below = pool.some(Role::named(d), key);
        assert!(sort.tests_range(either, &pool));
        assert!(!sort.tests_range(below, &pool) && !sort.tests_range(a, &pool));
    }
}
