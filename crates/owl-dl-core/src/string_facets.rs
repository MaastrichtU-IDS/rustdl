//! #722: keep axioms that use a facet-restricted `xsd:string`, weakened where that is
//! sound, instead of dropping them.
//!
//! `DatatypeRestriction(xsd:string xsd:pattern "…")` (and the `length` facets) has no
//! `DKey` lowering, and a `DatatypeDefinition` has no lowering at all, so before this pass
//! every axiom using either was dropped whole. The OWL 2 idiom for `xsd:date` and friends
//! is exactly such a definition, so the clash in
//!
//! ```text
//! DatatypeDefinition(:date DatatypeRestriction(xsd:string xsd:pattern "…"))
//! DataPropertyRange(:birthDate :date)
//! SubClassOf(:Person DataSomeValuesFrom(:birthDate xsd:integer))
//! ```
//!
//! was missed, though it does not depend on the pattern.
//!
//! This pass rewrites a component that conversion **rejected**, in two ways (a component
//! that converts is never touched, so nothing that converts today changes):
//!
//! 1. **Definition substitution (exact).** A use of a datatype `:d` that has a
//!    `DatatypeDefinition(:d R)` is replaced by `R`, at every polarity: the definition
//!    states `:d ≡ R`, so the rewritten axiom is entailed. With several definitions the
//!    first (in conversion order) is used; the others are still entailed equal to it, and
//!    that extra content is lost — the definitions themselves stay recorded in `dropped`.
//! 2. **String-facet weakening (an approximation).** A `DatatypeRestriction` whose base is
//!    exactly `xsd:string` and whose facets are all `length` / `minLength` / `maxLength` /
//!    `pattern` is replaced by `xsd:string`, **only at a positive occurrence**: there a
//!    larger range gives a weaker axiom, so every entailment of the result is an
//!    entailment of the original. A negative occurrence is left alone, so the axiom still
//!    drops as before.
//! 3. **Derived string types (an approximation).** The six string datatypes OWL 2 derives
//!    from `xsd:string` (`xsd:normalizedString`, `token`, `language`, `Name`, `NCName`,
//!    `NMTOKEN`), bare or restricted by the same string facets, are replaced by
//!    `xsd:string` under the same rule: only at a positive occurrence. Each value space is
//!    a subset of `xsd:string`'s (OWL 2 Structural Specification §4.3), so the
//!    replacement is again a larger range. Literals typed with these datatypes (in a
//!    `DataOneOf` or `DataHasValue`) are not touched.
//!
//! Polarity: the `SubClassOf` superclass, a `ClassAssertion`, the class of a domain or
//! object-property range axiom and a `DataPropertyRange` are positive; the `SubClassOf`
//! subclass is negative. `ObjectComplementOf`, `DataComplementOf`, the filler of an
//! object max cardinality and the range of a data max cardinality flip it; an exact
//! cardinality, `DisjointClasses` and `DisjointUnion` give both, and neither is weakened.
//! `EquivalentClasses` is split into its pairwise `SubClassOf`s (exact), each weakened on
//! its own polarities.
//!
//! **Signal (D10).** An axiom kept only through weakening is recorded in `dropped` under
//! `"<kind>: approximated (… → xsd:string)"`, naming what was replaced: `string facet`
//! for a restricted `xsd:string`, `xsd:language` for a bare derived type, `xsd:token
//! facet` for a restricted one (several are joined with `, `). So
//! `completeness_guaranteed` stays false and every consumer that reads `dropped` stays
//! fail-closed.
//!
//! `RUSTDL_STRING_FACET_WEAKENING=0` turns the pass off (default on).

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};

use horned_owl::model::{
    Build, ClassAssertion, ClassExpression, Component, DataPropertyDomain, DataPropertyRange,
    DataRange, Datatype, DisjointClasses, DisjointUnion, ForIRI, ObjectPropertyDomain,
    ObjectPropertyRange, SubClassOf,
};
use horned_owl::vocab::Facet;

const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const XSD_STRING: &str = "http://www.w3.org/2001/XMLSchema#string";

/// The string datatypes of the OWL 2 datatype map derived from `xsd:string` (OWL 2
/// Structural Specification §4.3). Each value space is a subset of `xsd:string`'s.
const DERIVED_STRING: [&str; 6] = [
    "normalizedString",
    "token",
    "language",
    "Name",
    "NCName",
    "NMTOKEN",
];

/// The `dropped` label suffix for an axiom kept only through weakening a restricted
/// `xsd:string` (see [`approximated_label`] for the general form).
pub const APPROXIMATED: &str = "approximated (string facet → xsd:string)";

/// The `dropped` label suffix naming what was weakened: `parts` are `string facet`,
/// `xsd:<derived>` or `xsd:<derived> facet`, in order.
#[must_use]
pub fn approximated_label<'p>(parts: impl IntoIterator<Item = &'p str>) -> String {
    let parts: Vec<&str> = parts.into_iter().collect();
    format!("approximated ({} → xsd:string)", parts.join(", "))
}

/// #722: whether conversion rewrites a rejected component that uses a defined datatype or
/// a facet-restricted `xsd:string` (see the module docs). Default ON;
/// `RUSTDL_STRING_FACET_WEAKENING=0` drops such axioms whole, as before.
#[must_use]
pub fn string_facet_weakening_enabled() -> bool {
    std::env::var_os("RUSTDL_STRING_FACET_WEAKENING").is_none_or(|v| v != "0")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Polarity {
    Pos,
    Neg,
    Both,
}

impl Polarity {
    fn flip(self) -> Self {
        match self {
            Self::Pos => Self::Neg,
            Self::Neg => Self::Pos,
            Self::Both => Self::Both,
        }
    }
}

/// #723 review F2: the most data-range nodes one component's rewrite may visit. A
/// definition used twice in the next one's body doubles at each level, so substituting a
/// chain of N such definitions is `2^N` nodes; past this budget the rewrite is abandoned
/// and the component drops as it did before the pass. Real definitions are a handful of
/// nodes.
pub const EXPANSION_BUDGET: usize = 10_000;

/// What became of a datatype definition, for its `dropped` label.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum DefState {
    /// A rejected component referenced it, but no rewrite using it was kept (a cycle,
    /// the size budget, or a use the conversion still rejects).
    Referenced,
    /// A kept rewrite substituted it.
    Substituted,
}

/// The datatype definitions of an ontology, by datatype IRI: the first body seen.
pub struct Definitions<A> {
    bodies: HashMap<String, DataRange<A>>,
    state: RefCell<HashMap<String, DefState>>,
    /// #722 (stage 2a): definitions some use of which was not kept exactly (dropped, weakened,
    /// partly lost, abandoned), or defined more than once. Only an untainted, substituted
    /// definition records nothing in `dropped`.
    tainted: RefCell<BTreeSet<String>>,
}

impl<A: ForIRI> Definitions<A> {
    /// Collect the definitions among `components`, in their order.
    pub fn collect<'c>(components: impl IntoIterator<Item = &'c Component<A>>) -> Self
    where
        A: 'c,
    {
        let mut bodies = HashMap::new();
        let mut tainted = BTreeSet::new();
        for c in components {
            if let Component::DatatypeDefinition(d) = c {
                let iri = d.kind.0.to_string();
                match bodies.entry(iri) {
                    std::collections::hash_map::Entry::Occupied(e) => {
                        tainted.insert(e.key().clone());
                    }
                    std::collections::hash_map::Entry::Vacant(e) => {
                        e.insert(d.range.clone());
                    }
                }
            }
        }
        Self {
            bodies,
            state: RefCell::new(HashMap::new()),
            tainted: RefCell::new(tainted),
        }
    }

    fn mark(&self, iri: &str, to: DefState) {
        let mut st = self.state.borrow_mut();
        let e = st.entry(iri.to_string()).or_insert(to);
        if to > *e {
            *e = to;
        }
    }

    /// Record that the rewrite `rw` was kept: every definition it substituted counts as
    /// substituted.
    pub fn kept(&self, rw: &Rewrite<A>, exact: bool) {
        for iri in &rw.defs {
            self.mark(iri, DefState::Substituted);
        }
        if !exact || rw.weakened {
            self.taint(&rw.referenced);
        }
    }

    /// Record that the uses of `iris` in a component were not all kept exactly.
    pub fn taint(&self, iris: &[String]) {
        self.tainted.borrow_mut().extend(iris.iter().cloned());
    }

    /// The `dropped` label for a `DatatypeDefinition` component, once every component has
    /// been converted. A definition is never converted itself, so it always lands in
    /// `dropped`; the label says whether its body was substituted somewhere.
    #[must_use]
    pub fn label(&self, c: &Component<A>) -> Option<String> {
        let Component::DatatypeDefinition(d) = c else {
            return None;
        };
        let state = self.state.borrow().get(d.kind.0.as_ref()).copied();
        // #722 PR2a: every use was substituted and converted exactly, so the definition
        // is fully accounted for: nothing to record.
        if state == Some(DefState::Substituted)
            && !self.tainted.borrow().contains(d.kind.0.as_ref())
        {
            return None;
        }
        Some(match state {
            Some(DefState::Substituted) if !weakenable_parts(&d.range).is_empty() => format!(
                "DatatypeDefinition: {}",
                approximated_label(weakenable_parts(&d.range).iter().map(String::as_str))
            ),
            Some(DefState::Substituted) => "DatatypeDefinition: substituted at use sites".into(),
            Some(DefState::Referenced) => "DatatypeDefinition: not substituted".into(),
            None => "DatatypeDefinition: not used".into(),
        })
    }

    /// Whether there is nothing to substitute.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.bodies.is_empty()
    }
}

/// A rewritten component, or several (a split equivalence).
pub struct Rewrite<A> {
    /// The components to convert in place of the original.
    pub components: Vec<Component<A>>,
    /// Whether some occurrence was weakened (not just substituted).
    pub weakened: bool,
    /// Whether some definition was substituted.
    pub substituted: bool,
    /// The definitions substituted (datatype IRIs).
    pub defs: Vec<String>,
    /// The definitions referenced, substituted or not (a cycle).
    pub referenced: Vec<String>,
    /// What was weakened (`string facet`, `xsd:token`, `xsd:token facet`, …), sorted.
    pub weakened_parts: BTreeSet<String>,
}

impl<A> Rewrite<A> {
    /// The `dropped` label suffix for this rewrite when it weakened something.
    #[must_use]
    pub fn approximated_label(&self) -> String {
        approximated_label(self.weakened_parts.iter().map(String::as_str))
    }
}

struct Ctx<'d, A> {
    defs: &'d Definitions<A>,
    weakened: bool,
    substituted: bool,
    /// The definitions being expanded, to stop on a (non-OWL-2-DL) cycle.
    expanding: Vec<String>,
    /// The definitions substituted.
    used: Vec<String>,
    /// The definitions referenced.
    referenced: Vec<String>,
    /// What was weakened (see [`Rewrite::weakened_parts`]).
    parts: BTreeSet<String>,
    /// Data-range nodes visited, against [`EXPANSION_BUDGET`].
    nodes: usize,
    /// The budget ran out: the rewrite is abandoned.
    overflow: bool,
}

/// The derived string type `dt` names, by local name.
fn derived_string<A: ForIRI>(dt: &Datatype<A>) -> Option<&'static str> {
    let local = dt.0.as_ref().strip_prefix(XSD)?;
    DERIVED_STRING.iter().copied().find(|d| *d == local)
}

/// Whether `dr` may be weakened to `xsd:string` at a positive occurrence, and what to call
/// it in the label: a restriction of exactly `xsd:string` by string facets only (`string
/// facet`), a bare derived string type (`xsd:token`), or one restricted by string facets
/// only (`xsd:token facet`).
fn weakenable_part<A: ForIRI>(dr: &DataRange<A>) -> Option<String> {
    match dr {
        // #722 stage 2b: a derived type with an exact key is kept as it is.
        DataRange::Datatype(dt) if crate::string_lang::derived_type(dt.0.as_ref()).is_some() => {
            None
        }
        DataRange::Datatype(dt) => derived_string(dt).map(|d| format!("xsd:{d}")),
        // #722 PR2a (stage 2b: or a derived type): a restriction with an exact key is kept.
        DataRange::DatatypeRestriction(dt, facets)
            if crate::string_lang::restriction(dt.0.as_ref(), facets).is_some() =>
        {
            None
        }
        DataRange::DatatypeRestriction(dt, facets)
            if facets.iter().all(|f| {
                matches!(
                    f.f,
                    Facet::Length | Facet::MinLength | Facet::MaxLength | Facet::Pattern
                )
            }) =>
        {
            if dt.0.as_ref() == XSD_STRING {
                Some("string facet".to_string())
            } else {
                derived_string(dt).map(|d| format!("xsd:{d} facet"))
            }
        }
        _ => None,
    }
}

/// `xsd:string`, as a data range.
fn xsd_string<A: ForIRI>() -> DataRange<A> {
    DataRange::Datatype(Build::<A>::new().datatype(XSD_STRING))
}

impl<A: ForIRI> Ctx<'_, A> {
    /// `xsd:string` in place of a weakenable `dr` at a positive occurrence; `dr` itself
    /// anywhere else.
    fn weaken(&mut self, dr: &DataRange<A>, pol: Polarity) -> DataRange<A> {
        match weakenable_part(dr) {
            Some(part) if pol == Polarity::Pos => {
                self.weakened = true;
                self.parts.insert(part);
                xsd_string()
            }
            _ => dr.clone(),
        }
    }

    fn data_range(&mut self, dr: &DataRange<A>, pol: Polarity) -> DataRange<A> {
        self.nodes += 1;
        if self.nodes > EXPANSION_BUDGET {
            self.overflow = true;
            return dr.clone();
        }
        crate::nesting::deep(|| match dr {
            DataRange::Datatype(dt) => {
                let iri = dt.0.to_string();
                let Some(body) = self.defs.bodies.get(&iri) else {
                    return self.weaken(dr, pol);
                };
                self.defs.mark(&iri, DefState::Referenced);
                if !self.referenced.contains(&iri) {
                    self.referenced.push(iri.clone());
                }
                if self.expanding.contains(&iri) {
                    return dr.clone();
                }
                self.substituted = true;
                if !self.used.contains(&iri) {
                    self.used.push(iri.clone());
                }
                self.expanding.push(iri);
                let out = self.data_range(body, pol);
                self.expanding.pop();
                out
            }
            DataRange::DatatypeRestriction(..) => self.weaken(dr, pol),
            DataRange::DataIntersectionOf(ms) => {
                DataRange::DataIntersectionOf(ms.iter().map(|m| self.data_range(m, pol)).collect())
            }
            DataRange::DataUnionOf(ms) => {
                DataRange::DataUnionOf(ms.iter().map(|m| self.data_range(m, pol)).collect())
            }
            DataRange::DataComplementOf(inner) => {
                DataRange::DataComplementOf(Box::new(self.data_range(inner, pol.flip())))
            }
            DataRange::DataOneOf(_) => dr.clone(),
        })
    }

    fn class(&mut self, ce: &ClassExpression<A>, pol: Polarity) -> ClassExpression<A> {
        use ClassExpression as C;
        crate::nesting::deep(|| match ce {
            C::ObjectIntersectionOf(ms) => {
                C::ObjectIntersectionOf(ms.iter().map(|m| self.class(m, pol)).collect())
            }
            C::ObjectUnionOf(ms) => {
                C::ObjectUnionOf(ms.iter().map(|m| self.class(m, pol)).collect())
            }
            C::ObjectComplementOf(inner) => {
                C::ObjectComplementOf(Box::new(self.class(inner, pol.flip())))
            }
            C::ObjectSomeValuesFrom { ope, bce } => C::ObjectSomeValuesFrom {
                ope: ope.clone(),
                bce: Box::new(self.class(bce, pol)),
            },
            C::ObjectAllValuesFrom { ope, bce } => C::ObjectAllValuesFrom {
                ope: ope.clone(),
                bce: Box::new(self.class(bce, pol)),
            },
            C::ObjectMinCardinality { n, ope, bce } => C::ObjectMinCardinality {
                n: *n,
                ope: ope.clone(),
                bce: Box::new(self.class(bce, pol)),
            },
            C::ObjectMaxCardinality { n, ope, bce } => C::ObjectMaxCardinality {
                n: *n,
                ope: ope.clone(),
                bce: Box::new(self.class(bce, pol.flip())),
            },
            C::ObjectExactCardinality { n, ope, bce } => C::ObjectExactCardinality {
                n: *n,
                ope: ope.clone(),
                bce: Box::new(self.class(bce, Polarity::Both)),
            },
            C::DataSomeValuesFrom { dp, dr } => C::DataSomeValuesFrom {
                dp: dp.clone(),
                dr: self.data_range(dr, pol),
            },
            C::DataAllValuesFrom { dp, dr } => C::DataAllValuesFrom {
                dp: dp.clone(),
                dr: self.data_range(dr, pol),
            },
            C::DataMinCardinality { n, dp, dr } => C::DataMinCardinality {
                n: *n,
                dp: dp.clone(),
                dr: self.data_range(dr, pol),
            },
            C::DataMaxCardinality { n, dp, dr } => C::DataMaxCardinality {
                n: *n,
                dp: dp.clone(),
                dr: self.data_range(dr, pol.flip()),
            },
            C::DataExactCardinality { n, dp, dr } => C::DataExactCardinality {
                n: *n,
                dp: dp.clone(),
                dr: self.data_range(dr, Polarity::Both),
            },
            C::Class(_)
            | C::ObjectOneOf(_)
            | C::ObjectHasValue { .. }
            | C::ObjectHasSelf(_)
            | C::DataHasValue { .. } => ce.clone(),
        })
    }
}

/// The rewrite of a component conversion rejected, or `None` when the pass changes
/// nothing (no defined datatype used, no positive weakenable restriction, or a kind it
/// does not handle). See the module docs.
#[must_use]
pub fn rewrite<A: ForIRI>(c: &Component<A>, defs: &Definitions<A>) -> Option<Rewrite<A>> {
    use Polarity::{Both, Neg, Pos};
    let mut cx = Ctx {
        defs,
        weakened: false,
        substituted: false,
        expanding: Vec::new(),
        used: Vec::new(),
        referenced: Vec::new(),
        parts: BTreeSet::new(),
        nodes: 0,
        overflow: false,
    };
    let components = match c {
        Component::SubClassOf(ax) => vec![Component::SubClassOf(SubClassOf {
            sub: cx.class(&ax.sub, Neg),
            sup: cx.class(&ax.sup, Pos),
        })],
        Component::EquivalentClasses(eq) => {
            let ms = &eq.0;
            let mut out = Vec::new();
            for (i, sub) in ms.iter().enumerate() {
                for (j, sup) in ms.iter().enumerate() {
                    if i != j {
                        out.push(Component::SubClassOf(SubClassOf {
                            sub: cx.class(sub, Neg),
                            sup: cx.class(sup, Pos),
                        }));
                    }
                }
            }
            out
        }
        Component::DisjointClasses(d) => vec![Component::DisjointClasses(DisjointClasses(
            d.0.iter().map(|m| cx.class(m, Both)).collect(),
        ))],
        Component::DisjointUnion(DisjointUnion(cls, ms)) => {
            vec![Component::DisjointUnion(DisjointUnion(
                cls.clone(),
                ms.iter().map(|m| cx.class(m, Both)).collect(),
            ))]
        }
        Component::ClassAssertion(ax) => vec![Component::ClassAssertion(ClassAssertion {
            ce: cx.class(&ax.ce, Pos),
            i: ax.i.clone(),
        })],
        Component::ObjectPropertyDomain(ax) => {
            vec![Component::ObjectPropertyDomain(ObjectPropertyDomain {
                ope: ax.ope.clone(),
                ce: cx.class(&ax.ce, Pos),
            })]
        }
        Component::ObjectPropertyRange(ax) => {
            vec![Component::ObjectPropertyRange(ObjectPropertyRange {
                ope: ax.ope.clone(),
                ce: cx.class(&ax.ce, Pos),
            })]
        }
        Component::DataPropertyDomain(ax) => {
            vec![Component::DataPropertyDomain(DataPropertyDomain {
                dp: ax.dp.clone(),
                ce: cx.class(&ax.ce, Pos),
            })]
        }
        Component::DataPropertyRange(ax) => vec![Component::DataPropertyRange(DataPropertyRange {
            dp: ax.dp.clone(),
            dr: cx.data_range(&ax.dr, Pos),
        })],
        _ => return None,
    };
    // An equivalence is split only to weaken or substitute something; otherwise the
    // rewrite is the original and there is nothing to gain.
    // F2: past the budget the rewrite is abandoned, so the component drops as before
    // (its definitions are labelled "not substituted").
    if cx.overflow {
        defs.taint(&cx.referenced);
        return None;
    }
    if !cx.weakened && !cx.substituted {
        return None;
    }
    Some(Rewrite {
        components,
        weakened: cx.weakened,
        substituted: cx.substituted,
        defs: cx.used,
        referenced: cx.referenced,
        weakened_parts: cx.parts,
    })
}

/// What `dr` contains that a positive occurrence weakens (for a definition's label).
fn weakenable_parts<A: ForIRI>(dr: &DataRange<A>) -> BTreeSet<String> {
    fn walk<A: ForIRI>(dr: &DataRange<A>, out: &mut BTreeSet<String>) {
        crate::nesting::deep(|| match dr {
            DataRange::Datatype(_) | DataRange::DatatypeRestriction(..) => {
                out.extend(weakenable_part(dr));
            }
            DataRange::DataIntersectionOf(ms) | DataRange::DataUnionOf(ms) => {
                for m in ms {
                    walk(m, out);
                }
            }
            DataRange::DataComplementOf(inner) => walk(inner, out),
            DataRange::DataOneOf(_) => {}
        });
    }
    let mut out = BTreeSet::new();
    walk(dr, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use horned_owl::io::ParserConfiguration;
    use horned_owl::io::ofn::reader::read as read_ofn;
    use horned_owl::model::RcStr;
    use horned_owl::ontology::set::SetOntology;

    /// A restriction with no exact key (#722 (stage 2a)): its minimal automaton needs 2^15
    /// states, over the compile budget's 16,384, so it is still weakened where positive.
    const R: &str = r#"DatatypeRestriction(xsd:string xsd:pattern "[ab]*a[ab]{15}")"#;
    /// A restriction with an exact key: kept as it is, at every polarity.
    const EXACT: &str = r#"DatatypeRestriction(xsd:string xsd:pattern "[a-z]+")"#;

    #[test]
    fn r_has_no_exact_key_and_exact_has_one() {
        let facets = |body: &str| {
            let cs = components(&format!("DataPropertyRange(:p {body})"));
            match &cs[0] {
                Component::DataPropertyRange(r) => match &r.dr {
                    DataRange::DatatypeRestriction(_, f) => f.clone(),
                    _ => panic!("a restriction"),
                },
                _ => panic!("a range"),
            }
        };
        assert!(crate::string_lang::restriction(XSD_STRING, &facets(R)).is_none());
        assert!(crate::string_lang::restriction(XSD_STRING, &facets(EXACT)).is_some());
    }

    #[test]
    fn an_exactly_keyed_restriction_is_not_weakened() {
        for body in [
            format!("DataPropertyRange(:p {EXACT})"),
            format!("SubClassOf(:A DataSomeValuesFrom(:p {EXACT}))"),
            format!("ClassAssertion(DataSomeValuesFrom(:p {EXACT}) :a)"),
        ] {
            assert!(rewritten(&body).is_none(), "{body}");
        }
        // Through a definition: substituted, not weakened, and labelled with nothing once
        // its only use is kept exactly.
        let cs = components(&format!(
            "DatatypeDefinition(:d {EXACT}) DataPropertyRange(:p :d)"
        ));
        let defs = Definitions::collect(&cs);
        let range = cs
            .iter()
            .find(|c| matches!(c, Component::DataPropertyRange(_)))
            .expect("the range");
        let def = cs
            .iter()
            .find(|c| matches!(c, Component::DatatypeDefinition(_)))
            .expect("the definition");
        let rw = rewrite(range, &defs).expect("rewrite");
        assert!(rw.substituted && !rw.weakened);
        assert!(format!("{:?}", rw.components).contains("f: Pattern"));
        defs.kept(&rw, true);
        assert_eq!(defs.label(def), None);
        // A use kept with a loss taints it.
        defs.kept(&rw, false);
        assert_eq!(
            defs.label(def).as_deref(),
            Some("DatatypeDefinition: substituted at use sites")
        );
        // Defined twice: never silent.
        let cs = components(&format!(
            "DatatypeDefinition(:d {EXACT}) DatatypeDefinition(:d xsd:string) DataPropertyRange(:p :d)"
        ));
        let defs = Definitions::collect(&cs);
        let range = cs
            .iter()
            .find(|c| matches!(c, Component::DataPropertyRange(_)))
            .expect("the range");
        let rw = rewrite(range, &defs).expect("rewrite");
        defs.kept(&rw, true);
        let def = cs
            .iter()
            .find(|c| matches!(c, Component::DatatypeDefinition(_)))
            .expect("the definition");
        assert!(defs.label(def).is_some());
    }

    fn components(body: &str) -> Vec<Component<RcStr>> {
        let src = format!(
            "Prefix(:=<http://t/>)\nPrefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n\
             Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\nOntology(<http://t/o>\n{body}\n)\n"
        );
        let (onto, _): (SetOntology<RcStr>, _) = read_ofn(
            &mut std::io::Cursor::new(src),
            ParserConfiguration::default(),
        )
        .expect("parse");
        onto.iter()
            .map(|ac| ac.component.clone())
            .filter(|c| !matches!(c, Component::OntologyID(_) | Component::DocIRI(_)))
            .collect()
    }

    /// The rewrite of the one non-definition axiom in `body`, as functional syntax.
    fn rewritten(body: &str) -> Option<(String, bool)> {
        let cs = components(body);
        let defs = Definitions::collect(&cs);
        let ax = cs
            .iter()
            .find(|c| {
                !matches!(
                    c,
                    Component::DatatypeDefinition(_) | Component::DeclareDatatype(_)
                )
            })
            .expect("one axiom");
        rewrite(ax, &defs).map(|rw| (format!("{:?}", rw.components), rw.weakened))
    }

    #[test]
    fn positive_occurrences_are_weakened() {
        for body in [
            format!("DataPropertyRange(:p {R})"),
            format!("SubClassOf(:A DataSomeValuesFrom(:p {R}))"),
            format!("SubClassOf(:A DataAllValuesFrom(:p {R}))"),
            format!("SubClassOf(:A DataMinCardinality(1 :p {R}))"),
            format!(
                "SubClassOf(:A ObjectComplementOf(ObjectComplementOf(DataSomeValuesFrom(:p {R}))))"
            ),
            format!("SubClassOf(:A DataMaxCardinality(1 :p DataComplementOf({R})))"),
            format!(
                "SubClassOf(:A ObjectMaxCardinality(1 :r ObjectComplementOf(DataSomeValuesFrom(:p {R}))))"
            ),
            format!("SubClassOf(DataMaxCardinality(1 :p {R}) :A)"),
            format!("ClassAssertion(DataSomeValuesFrom(:p {R}) :a)"),
        ] {
            let (out, weakened) = rewritten(&body).unwrap_or_else(|| panic!("no rewrite: {body}"));
            assert!(weakened, "{body}");
            assert!(!out.contains("f: Pattern"), "{body} -> {out}");
        }
    }

    #[test]
    fn negative_and_mixed_occurrences_are_left_alone() {
        for body in [
            format!("SubClassOf(DataSomeValuesFrom(:p {R}) :A)"),
            format!("SubClassOf(:A ObjectComplementOf(DataSomeValuesFrom(:p {R})))"),
            format!("DataPropertyRange(:p DataComplementOf({R}))"),
            format!("SubClassOf(:A DataMaxCardinality(1 :p {R}))"),
            format!("SubClassOf(:A DataExactCardinality(1 :p {R}))"),
            format!("SubClassOf(:A ObjectMaxCardinality(1 :r DataSomeValuesFrom(:p {R})))"),
            format!("SubClassOf(:A ObjectExactCardinality(1 :r DataSomeValuesFrom(:p {R})))"),
            format!("DisjointClasses(:A DataSomeValuesFrom(:p {R}))"),
            "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:string xsd:minInclusive \"a\")))".to_string(),
            "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:minInclusive \"a\")))".to_string(),
        ] {
            assert!(rewritten(&body).is_none(), "{body}");
        }
    }

    #[test]
    fn a_definition_is_substituted_at_both_polarities_and_weakened_only_where_positive() {
        let def = format!("DatatypeDefinition(:d {R})");
        let (out, weakened) =
            rewritten(&format!("{def} SubClassOf(DataSomeValuesFrom(:p :d) :A)")).expect("subst");
        assert!(!weakened && out.contains("f: Pattern"), "{out}");
        let (out, weakened) =
            rewritten(&format!("{def} DataPropertyRange(:p :d)")).expect("weakened");
        assert!(weakened && !out.contains("f: Pattern"), "{out}");
        let (out, weakened) =
            rewritten("DatatypeDefinition(:d xsd:integer) DataPropertyRange(:p :d)")
                .expect("exact");
        assert!(!weakened && out.contains("integer"), "{out}");
    }

    #[test]
    fn an_equivalence_splits_and_weakens_each_direction_on_its_own() {
        let (out, weakened) =
            rewritten(&format!("EquivalentClasses(:A DataSomeValuesFrom(:p {R}))")).expect("split");
        assert!(weakened);
        // A ⊑ ∃p.string (weakened) and ∃p.R ⊑ A (left alone).
        assert_eq!(out.matches("SubClassOf(SubClassOf").count(), 2, "{out}");
        assert_eq!(out.matches("f: Pattern").count(), 1, "{out}");
    }

    /// The six derived string types, bare and with string facets.
    /// #722 stage 2b: a derived type keys exactly, bare or restricted, so only one restricted
    /// by a pattern over the compile budget (`R`'s) is still weakened.
    fn derived_ranges() -> Vec<(String, &'static str)> {
        DERIVED_STRING
            .iter()
            .map(|d| {
                (
                    format!("DatatypeRestriction(xsd:{d} xsd:pattern \"[ab]*a[ab]{{15}}\")"),
                    "facet",
                )
            })
            .collect()
    }

    /// #722 stage 2b: the derived types with an exact key, bare or restricted, are kept as
    /// they are at every polarity (they were weakened where positive, PR0).
    #[test]
    fn keyable_derived_string_types_are_not_weakened() {
        for d in DERIVED_STRING {
            for r in [
                format!("xsd:{d}"),
                format!("DatatypeRestriction(xsd:{d} xsd:maxLength \"3\"^^xsd:integer)"),
            ] {
                for body in [
                    format!("DataPropertyRange(:p {r})"),
                    format!("SubClassOf(:A DataSomeValuesFrom(:p {r}))"),
                    format!("ClassAssertion(DataSomeValuesFrom(:p {r}) :a)"),
                ] {
                    assert!(
                        rewritten(&body).is_none_or(|(_, weakened)| !weakened),
                        "{body}"
                    );
                }
            }
        }
    }

    #[test]
    fn derived_string_types_are_weakened_where_positive() {
        for (r, _) in derived_ranges() {
            for body in [
                format!("DataPropertyRange(:p {r})"),
                format!("SubClassOf(:A DataSomeValuesFrom(:p {r}))"),
                format!("SubClassOf(:A DataAllValuesFrom(:p {r}))"),
                format!("SubClassOf(:A DataMinCardinality(1 :p {r}))"),
                format!("SubClassOf(:A DataMaxCardinality(1 :p DataComplementOf({r})))"),
                format!("SubClassOf(DataMaxCardinality(1 :p {r}) :A)"),
                format!("ClassAssertion(DataSomeValuesFrom(:p {r}) :a)"),
            ] {
                let (out, weakened) =
                    rewritten(&body).unwrap_or_else(|| panic!("no rewrite: {body}"));
                assert!(weakened, "{body}");
                for d in DERIVED_STRING {
                    assert!(!out.contains(&format!("#{d}\"")), "{body} -> {out}");
                }
                assert!(out.contains("XMLSchema#string"), "{body} -> {out}");
            }
        }
    }

    #[test]
    fn derived_string_types_are_left_alone_where_negative_or_mixed() {
        for (r, _) in derived_ranges() {
            for body in [
                format!("SubClassOf(DataSomeValuesFrom(:p {r}) :A)"),
                format!("SubClassOf(:A ObjectComplementOf(DataSomeValuesFrom(:p {r})))"),
                format!("DataPropertyRange(:p DataComplementOf({r}))"),
                format!("SubClassOf(:A DataMaxCardinality(1 :p {r}))"),
                format!("SubClassOf(:A DataExactCardinality(1 :p {r}))"),
                format!("SubClassOf(:A ObjectMaxCardinality(1 :r DataSomeValuesFrom(:p {r})))"),
                format!("DisjointClasses(:A DataSomeValuesFrom(:p {r}))"),
            ] {
                assert!(rewritten(&body).is_none(), "{body}");
            }
        }
    }

    #[test]
    fn derived_literals_and_non_string_facets_are_not_touched() {
        for body in [
            "SubClassOf(:A DataSomeValuesFrom(:p DataOneOf(\"abc\"^^xsd:token)))",
            "SubClassOf(:A DataHasValue(:p \"en\"^^xsd:language))",
            "DataPropertyRange(:p DataOneOf(\"a\"^^xsd:NCName \"b\"^^xsd:Name))",
            "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(xsd:token xsd:minInclusive \"a\")))",
            "DataPropertyRange(:p xsd:anyURI)",
            "DataPropertyRange(:p <http://www.w3.org/2001/XMLSchema#tokens>)",
            // #725 review F1: a derived type's local name in another namespace is a custom
            // datatype, whose value space is unconstrained; it must not be weakened.
            "DataPropertyRange(:p :token)",
            "DataPropertyRange(:p <http://example.org/language>)",
            "DataPropertyRange(:p <http://www.w3.org/2001/XMLSchemaNCName>)",
            "SubClassOf(:A DataSomeValuesFrom(:p DatatypeRestriction(:Name xsd:maxLength \"3\"^^xsd:integer)))",
        ] {
            assert!(rewritten(body).is_none(), "{body}");
        }
    }

    #[test]
    fn the_label_names_what_was_weakened() {
        let label = |body: &str| {
            let cs = components(body);
            let defs = Definitions::collect(&cs);
            let ax = cs
                .iter()
                .find(|c| {
                    !matches!(
                        c,
                        Component::DatatypeDefinition(_) | Component::DeclareDatatype(_)
                    )
                })
                .expect("one axiom");
            rewrite(ax, &defs).expect("rewrite").approximated_label()
        };
        assert_eq!(label(&format!("DataPropertyRange(:p {R})")), APPROXIMATED);
        // #722 stage 2b: a derived base is weakened only when its restriction has no key.
        let rl = r#"DatatypeRestriction(xsd:language xsd:pattern "[ab]*a[ab]{15}")"#;
        let rt = r#"DatatypeRestriction(xsd:token xsd:pattern "[ab]*a[ab]{15}")"#;
        assert_eq!(
            label(&format!("DataPropertyRange(:p {rl})")),
            "approximated (xsd:language facet → xsd:string)"
        );
        assert_eq!(
            label(&format!(
                "DataPropertyRange(:p DataIntersectionOf(xsd:Name {R} {rt}))"
            )),
            "approximated (string facet, xsd:token facet → xsd:string)"
        );
        // A definition of a derived type: substituted, then weakened where positive.
        let cs = components(&format!(
            "DatatypeDefinition(:d {rt}) DataPropertyRange(:p :d)"
        ));
        let defs = Definitions::collect(&cs);
        let range = cs
            .iter()
            .find(|c| matches!(c, Component::DataPropertyRange(_)))
            .expect("the range");
        let def = cs
            .iter()
            .find(|c| matches!(c, Component::DatatypeDefinition(_)))
            .expect("the definition");
        let rw = rewrite(range, &defs).expect("rewrite");
        assert!(rw.weakened && rw.substituted);
        defs.kept(&rw, false);
        assert_eq!(
            defs.label(def).expect("a definition"),
            "DatatypeDefinition: approximated (xsd:token facet → xsd:string)"
        );
    }

    #[test]
    fn a_definition_cycle_terminates() {
        let out = rewritten(
            "DatatypeDefinition(:d :e) DatatypeDefinition(:e :d) DataPropertyRange(:p :d)",
        );
        assert!(out.is_some());
    }
}
