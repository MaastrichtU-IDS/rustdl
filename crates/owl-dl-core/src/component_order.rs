//! Sorts an ontology's components into exactly their derived `Ord`, without comparing
//! most pairs through it.
//!
//! The derived order walks `Component` → `ClassExpression` → IRI and ends in a comparison of
//! strings that share long prefixes. [`sort`] computes one 128-bit key per component and
//! compares components only where two keys are equal.
//!
//! **Why the order is the same.** The key is a truncated *order-preserving code* of the
//! component: a sequence of fixed-width fields, written from the highest bit down, in the
//! order in which the derived `Ord` compares them.
//!
//! * An enum writes its variant's declaration index, which is what the derived `Ord` compares
//!   first. A `u32` writes itself.
//! * An IRI or a blank-node label writes its *rank*: its position among the distinct strings
//!   the keys mention. Strings are equal exactly when their ranks are, and ordered as their
//!   ranks are. (The derived `Ord` compares the IRI type `A`; `A: Borrow<str>` promises that
//!   it orders as its text does.)
//! * A list writes 1 before each element and 0 at its end, so a proper prefix is smaller, as
//!   for `Vec`.
//! * The fields already written determine what the next field is and how wide it is, and
//!   whether the walk stops there (no room left, or a part that is not coded, such as a
//!   literal). So take two components and the first field in which their codes differ: it
//!   stands at the same bits in both, everything the derived `Ord` compares before it is equal,
//!   and its own order is the order of the components.
//!
//! Hence `key(a) < key(b)` implies `a < b`. Components with equal keys are compared by the
//! full `Ord`, annotations included. The comparison used is therefore the derived `Ord` itself.
//!
//! **Ties, duplicates, stability.** Two components that `Ord` calls equal are structurally
//! equal (both are derived), so the unstable sort's choice between them cannot be seen in what
//! conversion reads from them.
use hashbrown::HashMap;
use horned_owl::model::{
    AnnotatedComponent, AnnotationSubject, ClassExpression, Component, ForIRI, Individual, Kinded,
    ObjectPropertyExpression,
};

/// The width of a rank. Four names fit in a key, so `A ⊑ ∃r.B` is coded completely.
const NAME_BITS: u32 = 28;
/// The width of a component's kind (47 kinds) and of a class expression's variant (18).
const KIND_BITS: u32 = 7;
const CLASS_BITS: u32 = 5;

/// A string by address and length. The components outlive the map, so equal addresses and
/// lengths mean equal bytes. (Equal strings at different addresses get the same rank.)
type Address = (*const u8, usize);

fn address(s: &str) -> Address {
    (s.as_ptr(), s.len())
}

/// Sorts `components` into the order of `components.sort_unstable()`.
pub(crate) fn sort<A: ForIRI>(components: &mut Vec<&AnnotatedComponent<A>>) {
    sort_with(components, NAME_BITS);
}

fn sort_with<A: ForIRI>(components: &mut Vec<&AnnotatedComponent<A>>, name_bits: u32) {
    let mut names: Vec<&str> = Vec::new();
    let mut ranks: HashMap<Address, u32> = HashMap::new();
    for ac in components.iter() {
        code(&ac.component, name_bits, |s| {
            if ranks.insert(address(s), 0).is_none() {
                names.push(s);
            }
            0
        });
    }
    names.sort_unstable();
    let mut rank = 0u32;
    for (i, s) in names.iter().enumerate() {
        if i > 0 && names[i - 1] != *s {
            rank += 1;
        }
        ranks.insert(address(s), rank);
    }
    drop(names);
    if rank >> name_bits != 0 {
        // More names than a field can hold.
        components.sort_unstable();
        return;
    }
    let mut keyed: Vec<(u128, &AnnotatedComponent<A>)> = components
        .iter()
        .map(|ac| {
            let key = code(&ac.component, name_bits, |s| ranks[&address(s)]);
            (key, *ac)
        })
        .collect();
    drop(ranks);
    keyed.sort_unstable_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(b.1)));
    components.clear();
    components.extend(keyed.into_iter().map(|(_, ac)| ac));
}

/// The key of `c`, with `rank` giving the value of each name. Which names it asks for does not
/// depend on the values `rank` returns.
fn code<'s, A: ForIRI>(
    c: &'s Component<A>,
    name_bits: u32,
    rank: impl FnMut(&'s str) -> u32,
) -> u128 {
    let mut key = Key {
        bits: 0,
        left: u128::BITS,
        name_bits,
        rank,
    };
    let _ = key.component(c);
    key.bits
}

struct Key<F> {
    bits: u128,
    /// How many low bits of `bits` are still free.
    left: u32,
    name_bits: u32,
    rank: F,
}

/// Each method appends the code of its argument. `None` ends the key: there was no room for a
/// field, or the rest of the component is not coded. Nothing may be appended after a `None`,
/// which `?` ensures.
impl<'s, F: FnMut(&'s str) -> u32> Key<F> {
    fn field(&mut self, value: u32, width: u32) -> Option<()> {
        debug_assert!(width >= 32 || value >> width == 0);
        self.left = self.left.checked_sub(width)?;
        self.bits |= u128::from(value) << self.left;
        Some(())
    }

    fn name(&mut self, s: &'s str) -> Option<()> {
        if self.left < self.name_bits {
            return None;
        }
        let rank = (self.rank)(s);
        self.field(rank, self.name_bits)
    }

    fn list<T>(
        &mut self,
        items: &'s [T],
        mut item: impl FnMut(&mut Self, &'s T) -> Option<()>,
    ) -> Option<()> {
        for x in items {
            self.field(1, 1)?;
            item(self, x)?;
        }
        self.field(0, 1)
    }

    fn individual<A: ForIRI>(&mut self, i: &'s Individual<A>) -> Option<()> {
        match i {
            Individual::Anonymous(a) => {
                self.field(0, 1)?;
                self.name(a.as_ref())
            }
            Individual::Named(n) => {
                self.field(1, 1)?;
                self.name(n.0.as_ref())
            }
        }
    }

    fn role<A: ForIRI>(&mut self, r: &'s ObjectPropertyExpression<A>) -> Option<()> {
        let (inverse, p) = match r {
            ObjectPropertyExpression::ObjectProperty(p) => (0, p),
            ObjectPropertyExpression::InverseObjectProperty(p) => (1, p),
        };
        self.field(inverse, 1)?;
        self.name(p.0.as_ref())
    }

    /// Recursion is at most `128 / CLASS_BITS` deep, however deep `c` is.
    fn class<A: ForIRI>(&mut self, c: &'s ClassExpression<A>) -> Option<()> {
        use ClassExpression as C;
        let variant = match c {
            C::Class(_) => 0,
            C::ObjectIntersectionOf(_) => 1,
            C::ObjectUnionOf(_) => 2,
            C::ObjectComplementOf(_) => 3,
            C::ObjectOneOf(_) => 4,
            C::ObjectSomeValuesFrom { .. } => 5,
            C::ObjectAllValuesFrom { .. } => 6,
            C::ObjectHasValue { .. } => 7,
            C::ObjectHasSelf(_) => 8,
            C::ObjectMinCardinality { .. } => 9,
            C::ObjectMaxCardinality { .. } => 10,
            C::ObjectExactCardinality { .. } => 11,
            C::DataSomeValuesFrom { .. } => 12,
            C::DataAllValuesFrom { .. } => 13,
            C::DataHasValue { .. } => 14,
            C::DataMinCardinality { .. } => 15,
            C::DataMaxCardinality { .. } => 16,
            C::DataExactCardinality { .. } => 17,
        };
        self.field(variant, CLASS_BITS)?;
        match c {
            C::Class(c) => self.name(c.0.as_ref()),
            C::ObjectIntersectionOf(xs) | C::ObjectUnionOf(xs) => self.list(xs, Self::class),
            C::ObjectComplementOf(x) => self.class(x),
            C::ObjectOneOf(xs) => self.list(xs, Self::individual),
            C::ObjectSomeValuesFrom { ope, bce } | C::ObjectAllValuesFrom { ope, bce } => {
                self.role(ope)?;
                self.class(bce)
            }
            C::ObjectHasValue { ope, i } => {
                self.role(ope)?;
                self.individual(i)
            }
            C::ObjectHasSelf(ope) => self.role(ope),
            C::ObjectMinCardinality { n, ope, bce }
            | C::ObjectMaxCardinality { n, ope, bce }
            | C::ObjectExactCardinality { n, ope, bce } => {
                self.field(*n, u32::BITS)?;
                self.role(ope)?;
                self.class(bce)
            }
            // Data ranges and literals are left to the full comparison.
            C::DataSomeValuesFrom { dp, .. }
            | C::DataAllValuesFrom { dp, .. }
            | C::DataHasValue { dp, .. } => {
                self.name(dp.0.as_ref())?;
                None
            }
            C::DataMinCardinality { n, dp, .. }
            | C::DataMaxCardinality { n, dp, .. }
            | C::DataExactCardinality { n, dp, .. } => {
                self.field(*n, u32::BITS)?;
                self.name(dp.0.as_ref())?;
                None
            }
        }
    }

    fn component<A: ForIRI>(&mut self, c: &'s Component<A>) -> Option<()> {
        use Component as C;
        // `ComponentKind` and `Component` come from one macro list, so they order alike.
        self.field(c.kind() as u32, KIND_BITS)?;
        match c {
            C::DeclareClass(ax) => self.name(ax.0.0.as_ref()),
            C::DeclareNamedIndividual(ax) => self.name(ax.0.0.as_ref()),
            C::SubClassOf(ax) => {
                self.class(&ax.sup)?;
                self.class(&ax.sub)
            }
            C::EquivalentClasses(ax) => self.list(&ax.0, Self::class),
            C::DisjointClasses(ax) => self.list(&ax.0, Self::class),
            C::SameIndividual(ax) => self.list(&ax.0, Self::individual),
            C::DifferentIndividuals(ax) => self.list(&ax.0, Self::individual),
            C::ClassAssertion(ax) => {
                self.class(&ax.ce)?;
                self.individual(&ax.i)
            }
            C::ObjectPropertyAssertion(ax) => {
                self.role(&ax.ope)?;
                self.individual(&ax.from)?;
                self.individual(&ax.to)
            }
            C::DataPropertyAssertion(ax) => {
                self.name(ax.dp.0.as_ref())?;
                self.individual(&ax.from)?;
                None
            }
            C::AnnotationAssertion(ax) => {
                match &ax.subject {
                    AnnotationSubject::IRI(i) => {
                        self.field(0, 1)?;
                        self.name(i.as_ref())?;
                    }
                    AnnotationSubject::AnonymousIndividual(a) => {
                        self.field(1, 1)?;
                        self.name(a.as_ref())?;
                    }
                }
                self.name(ax.ann.ap.0.as_ref())?;
                None
            }
            // The other kinds are few in any ontology: the full comparison orders them.
            _ => None,
        }
    }
}

#[cfg(test)]
#[path = "component_order_tests.rs"]
mod tests;
