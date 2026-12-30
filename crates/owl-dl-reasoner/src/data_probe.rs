//! #917: whether one data property includes another, or excludes it.
//!
//! `p ⊑ q` fails iff some individual has a `p`-value that is no `q`-value, and `p`, `q`
//! are disjoint unless some individual has a value of both. The value can be anything, so
//! asserting one literal decides neither: an axiom about that literal looks like one about
//! all of them, and a range may exclude it. [`decide`] therefore leaves the value open. A
//! fresh property `f` with `f ⊑ p`, `f` disjoint from `q`, and an individual with some
//! `f`-value is consistent iff `p ⊑ q` is not entailed; for disjointness `f ⊑ q` replaces
//! the disjointness. An inconsistency there is an entailment, whatever the ranges are.
//!
//! A "consistent" is definite unless the ontology has data ranges that may need reasoning
//! by cases, which no engine does (#589), or something was dropped. Then the query's module and single literals are
//! tried. One literal can refute the query; it proves it only when a told range lists all
//! the values there are. What neither settles is `Unknown`.
use std::time::{Duration, Instant};

use horned_owl::model::{
    Build, ClassAssertion, ClassExpression, Component, DataProperty, DataPropertyAssertion,
    DataRange, Datatype, DisjointDataProperties, ForIRI, FunctionalDataProperty, Literal,
    NegativeDataPropertyAssertion, SubDataPropertyOf,
};
use horned_owl::ontology::set::SetOntology;
use horned_owl::visitor::immutable::{Visit, Walk};

use crate::ReasonError;
use crate::justify::{
    Doubt, Entailment, PROBE_A, Verdict, data_values_undecided, extract_bot_module,
    inconsistent_with_doubt, logical_axioms, ontology_from, query_seed_signature, unnamed,
};

/// The fresh property. Its values are the ones a counterexample needs.
const PROBE_PROPERTY: &str = "urn:rustdl-justify-probe-dp";
const TOP_PROPERTY: &str = "http://www.w3.org/2002/07/owl#topDataProperty";
const XSD: &str = "http://www.w3.org/2001/XMLSchema#";
const LITERAL: &str = "http://www.w3.org/2000/01/rdf-schema#Literal";
/// How many literals one query tries, and for how long it starts new ones.
const MAX_LITERALS: usize = 24;
const LITERAL_BUDGET: Duration = Duration::from_secs(5);

/// The two properties of a query.
#[derive(Clone, Copy)]
pub(crate) enum Pair<'a> {
    /// `sub ⊑ sup`
    Sub { sub: &'a str, sup: &'a str },
    /// `a` and `b` have no value in common.
    Disjoint { a: &'a str, b: &'a str },
}

impl Pair<'_> {
    /// Axioms that hold in some extension of a model iff it is a counterexample.
    fn open_value<A: ForIRI>(self, b: &Build<A>) -> Vec<Component<A>> {
        let f = || b.data_property(PROBE_PROPERTY);
        let below = |p: &str| {
            Component::SubDataPropertyOf(SubDataPropertyOf {
                sub: f(),
                sup: b.data_property(p),
            })
        };
        let (first, second) = match self {
            Pair::Sub { sub, sup } => (
                below(sub),
                Component::DisjointDataProperties(DisjointDataProperties(vec![
                    f(),
                    b.data_property(sup),
                ])),
            ),
            Pair::Disjoint { a, b } => (below(a), below(b)),
        };
        vec![
            first,
            second,
            Component::ClassAssertion(ClassAssertion {
                ce: ClassExpression::DataSomeValuesFrom {
                    dp: f(),
                    dr: DataRange::Datatype(Datatype(b.iri(LITERAL))),
                },
                i: unnamed(b, PROBE_A),
            }),
        ]
    }

    /// The assertions that make `value` a counterexample.
    fn with_value<A: ForIRI>(self, b: &Build<A>, value: &Literal<A>) -> Vec<Component<A>> {
        let has = |p: &str| {
            Component::DataPropertyAssertion(DataPropertyAssertion {
                dp: b.data_property(p),
                from: unnamed(b, PROBE_A),
                to: value.clone(),
            })
        };
        match self {
            Pair::Sub { sub, sup } => vec![
                has(sub),
                Component::NegativeDataPropertyAssertion(NegativeDataPropertyAssertion {
                    dp: b.data_property(sup),
                    from: unnamed(b, PROBE_A),
                    to: value.clone(),
                }),
            ],
            Pair::Disjoint { a, b } => vec![has(a), has(b)],
        }
    }

    /// Whether a counterexample's value is a value of `p`.
    fn has_value_of(self, p: &str) -> bool {
        match self {
            Pair::Sub { sub, .. } => p == sub,
            Pair::Disjoint { a, b } => p == a || p == b,
        }
    }
}

/// Does `onto` entail `q`, whose properties are `pair`? See the module's comment.
pub(crate) fn decide<A: ForIRI>(
    onto: &SetOntology<A>,
    q: &Entailment,
    pair: Pair<'_>,
) -> Result<Verdict, ReasonError> {
    // Every value is one of the top property, which no engine reasons about.
    if matches!(pair, Pair::Sub { sup, .. } if sup == TOP_PROPERTY) {
        return Ok(Verdict::Entailed);
    }
    let b: Build<A> = Build::new();
    let (verdict, doubt) = inconsistent_with_doubt(onto, pair.open_value(&b))?;
    if verdict != Verdict::NotEntailed || !(doubt.cases || doubt.dropped) {
        return Ok(verdict);
    }
    // The doubt may lie outside the query's module, which has the same answer.
    let (fixed, logical) = logical_axioms(onto);
    let module = match query_seed_signature(q) {
        Some(seed) => extract_bot_module(&logical, &seed),
        None => logical,
    };
    let module_onto = ontology_from(&fixed, &module);
    // A dropped axiom is no reason to leave the ontology: in the module another one, such as a
    // `HasKey`, could be dropped for the query's axioms only.
    let (onto, (verdict, doubt)) = if doubt.cases {
        let answer = inconsistent_with_doubt(&module_onto, pair.open_value(&b))?;
        (&module_onto, answer)
    } else {
        (onto, (verdict, doubt))
    };
    let definite = verdict == Verdict::NotEntailed && !doubt.cases;
    if verdict == Verdict::Entailed || (definite && !doubt.dropped) {
        return Ok(verdict);
    }
    // A list whose values are all refuted is a proof, whatever the other lists gave.
    let start = Instant::now();
    let mut listed = listed_values(&module, pair, &b);
    if doubt.dropped {
        // The list that refutes a value of another one may be what was dropped.
        in_every_list(&mut listed, &b, start)?;
    }
    let mut counterexample = false;
    for values in &listed {
        match try_values(onto, pair, &b, values, start)? {
            Tried::AllRefuted => return Ok(Verdict::Entailed),
            Tried::Counterexample => counterexample = true,
            Tried::Open => {}
        }
    }
    // As before the lists: the caller reports the dropped axioms.
    if definite {
        return Ok(Verdict::NotEntailed);
    }
    if listed.is_empty() {
        let values = sample_values(onto, &b);
        let tried = try_values(onto, pair, &b, &values, start)?;
        counterexample = matches!(tried, Tried::Counterexample);
    }
    Ok(if counterexample {
        Verdict::NotEntailed
    } else {
        data_values_undecided()
    })
}

/// What single values say about a query.
enum Tried {
    /// One of them is a counterexample.
    Counterexample,
    /// None of them can be one.
    AllRefuted,
    Open,
}

fn try_values<A: ForIRI>(
    onto: &SetOntology<A>,
    pair: Pair<'_>,
    b: &Build<A>,
    values: &[Literal<A>],
    start: Instant,
) -> Result<Tried, ReasonError> {
    let mut all_refuted = values.len() <= MAX_LITERALS;
    for value in values.iter().take(MAX_LITERALS) {
        if start.elapsed() > LITERAL_BUDGET {
            return Ok(Tried::Open);
        }
        match inconsistent_with_doubt(onto, pair.with_value(b, value))? {
            (Verdict::NotEntailed, Doubt { cases: false, .. }) => return Ok(Tried::Counterexample),
            (Verdict::Entailed, _) => {}
            _ => all_refuted = false,
        }
    }
    Ok(if all_refuted {
        Tried::AllRefuted
    } else {
        Tried::Open
    })
}

/// The told lists of all the values a counterexample can have, the shortest first: the ranges
/// of its properties that are an enumeration or `xsd:boolean`. In a fixed order, not the set's.
fn listed_values<A: ForIRI>(
    axioms: &[Component<A>],
    pair: Pair<'_>,
    b: &Build<A>,
) -> Vec<Vec<Literal<A>>> {
    let mut lists: Vec<Vec<Literal<A>>> = axioms
        .iter()
        .filter_map(|c| match c {
            Component::DataPropertyRange(r) if pair.has_value_of(property_iri(&r.dp)) => {
                match &r.dr {
                    DataRange::DataOneOf(values) => Some(values.clone()),
                    DataRange::Datatype(d) if d.0.as_ref() == format!("{XSD}boolean") => {
                        Some(vec![
                            typed(b, "true", "boolean"),
                            typed(b, "false", "boolean"),
                        ])
                    }
                    _ => None,
                }
            }
            _ => None,
        })
        .collect();
    lists.sort_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)));
    lists.dedup();
    lists
}

/// Leave in each list only the values that are, or may be, in every other one too.
fn in_every_list<A: ForIRI>(
    lists: &mut [Vec<Literal<A>>],
    b: &Build<A>,
    start: Instant,
) -> Result<(), ReasonError> {
    let all = lists.to_vec();
    let checked = all.iter().filter(|l| l.len() <= MAX_LITERALS);
    for (at, list) in lists.iter_mut().enumerate() {
        for other in checked.clone().filter(|&l| *l != all[at]) {
            let mut kept = Vec::new();
            for value in list.iter().take(MAX_LITERALS) {
                let mut differs = true;
                for o in other {
                    differs = differs
                        && start.elapsed() <= LITERAL_BUDGET
                        && value != o
                        && are_different(value, o, b)?;
                }
                if !differs {
                    kept.push(value.clone());
                }
            }
            kept.extend(list.iter().skip(MAX_LITERALS).cloned());
            *list = kept;
        }
    }
    Ok(())
}

/// Whether two literals are different values: not both the one value of a functional property.
fn are_different<A: ForIRI>(
    x: &Literal<A>,
    y: &Literal<A>,
    b: &Build<A>,
) -> Result<bool, ReasonError> {
    let has = |v: &Literal<A>| {
        Component::DataPropertyAssertion(DataPropertyAssertion {
            dp: b.data_property(PROBE_PROPERTY),
            from: unnamed(b, PROBE_A),
            to: v.clone(),
        })
    };
    let functional =
        Component::FunctionalDataProperty(FunctionalDataProperty(b.data_property(PROBE_PROPERTY)));
    let onto = ontology_from(&[functional], &[has(x), has(y)]);
    let (consistent, _) = crate::is_consistent_with_stats(&onto)?;
    Ok(!consistent)
}

fn property_iri<A: ForIRI>(p: &DataProperty<A>) -> &str {
    p.0.as_ref()
}

fn typed<A: ForIRI>(b: &Build<A>, literal: &str, datatype: &str) -> Literal<A> {
    Literal::Datatype {
        literal: literal.to_owned(),
        datatype_iri: b.iri(format!("{XSD}{datatype}")),
    }
}

/// Values that may refute a query: an integer and a string that `onto` does not mention,
/// one value of each datatype it mentions, the literals it mentions (so also the limits of
/// its ranges), and the integers next to those.
fn sample_values<A: ForIRI>(onto: &SetOntology<A>, b: &Build<A>) -> Vec<Literal<A>> {
    struct Seen<A: ForIRI> {
        literals: Vec<Literal<A>>,
        datatypes: Vec<String>,
    }
    impl<A: ForIRI> Visit<A> for Seen<A> {
        fn visit_literal(&mut self, l: &Literal<A>) {
            self.literals.push(l.clone());
        }
        fn visit_datatype(&mut self, d: &Datatype<A>) {
            self.datatypes.push(d.0.to_string());
        }
    }
    let mut walk = Walk::new(Seen {
        literals: Vec::new(),
        datatypes: Vec::new(),
    });
    walk.set_ontology(onto);
    let mut seen = walk.into_visit();
    // The set's order is not fixed.
    seen.literals.sort();
    seen.literals.dedup();
    let integers: Vec<i64> = seen
        .literals
        .iter()
        .filter_map(|l| l.literal().trim().parse().ok())
        .collect();
    let mut fresh = 7_340_033;
    while integers.contains(&fresh) {
        fresh += 1;
    }
    let mut out = vec![
        typed(b, &fresh.to_string(), "integer"),
        typed(b, "urn:rustdl-justify-probe-value", "string"),
    ];
    for (name, value) in [
        ("boolean", "true"),
        ("boolean", "false"),
        ("double", "7340033.5"),
        ("float", "7340033.5"),
        ("decimal", "7340033.5"),
        ("date", "1907-05-23"),
        ("dateTime", "1907-05-23T01:02:03Z"),
        ("dateTimeStamp", "1907-05-23T01:02:03Z"),
        ("anyURI", "urn:rustdl-justify-probe-value"),
        ("byte", "101"),
        ("negativeInteger", "-7340033"),
    ] {
        if seen
            .datatypes
            .iter()
            .any(|d| d.strip_prefix(XSD) == Some(name))
        {
            out.push(typed(b, value, name));
        }
    }
    let neighbours: Vec<_> = integers
        .iter()
        .flat_map(|v| [v.saturating_sub(1), v.saturating_add(1)])
        .map(|v| typed(b, &v.to_string(), "integer"))
        .collect();
    out.extend(seen.literals);
    for n in neighbours {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    out
}
