#![allow(clippy::unwrap_used)]
use super::*;
use horned_owl::model::*;

type A = RcStr;
type Ce = ClassExpression<A>;

/// Random components over few names, so that long common prefixes of components are frequent.
struct Gen {
    state: u64,
    /// Two builders, so that equal IRIs also occur at different addresses.
    builds: [Build<A>; 2],
}

/// Names where one is a prefix of the next, and an empty one.
const NAMES: [&str; 9] = [
    "",
    "http://x/a",
    "http://x/a0",
    "http://x/a00",
    "http://x/b",
    "http://x/A",
    "http://x/é",
    "http://y",
    "urn:z",
];

impl Gen {
    fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1,
            builds: [Build::new_rc(), Build::new_rc()],
        }
    }
    fn below(&mut self, n: u32) -> u32 {
        self.state ^= self.state << 13;
        self.state ^= self.state >> 7;
        self.state ^= self.state << 17;
        u32::try_from((self.state >> 11) % u64::from(n)).unwrap()
    }
    fn iri(&mut self) -> IRI<A> {
        let build = self.below(2) as usize;
        let name = NAMES[self.below(9) as usize];
        self.builds[build].iri(name)
    }
    fn n(&mut self) -> u32 {
        [0, 1, 2, 256, u32::MAX][self.below(5) as usize]
    }
    fn ind(&mut self) -> Individual<A> {
        let i = self.iri();
        if self.below(3) == 0 {
            Individual::Anonymous(AnonymousIndividual(i.as_ref().into()))
        } else {
            Individual::Named(i.into())
        }
    }
    fn role(&mut self) -> ObjectPropertyExpression<A> {
        let p = ObjectProperty(self.iri());
        if self.below(3) == 0 {
            ObjectPropertyExpression::InverseObjectProperty(p)
        } else {
            ObjectPropertyExpression::ObjectProperty(p)
        }
    }
    fn literal(&mut self) -> Literal<A> {
        let literal = ["", "1", "10", "x"][self.below(4) as usize].to_string();
        match self.below(3) {
            0 => Literal::Simple { literal },
            1 => Literal::Language {
                literal,
                lang: ["de", "en"][self.below(2) as usize].to_string(),
            },
            _ => Literal::Datatype {
                literal,
                datatype_iri: self.iri(),
            },
        }
    }
    fn range(&mut self) -> DataRange<A> {
        match self.below(4) {
            0 => DataRange::DataOneOf(vec![self.literal(), self.literal()]),
            1 => DataRange::DataComplementOf(Box::new(DataRange::Datatype(self.iri().into()))),
            2 => DataRange::DatatypeRestriction(
                self.iri().into(),
                vec![FacetRestriction {
                    f: horned_owl::vocab::Facet::MinInclusive,
                    l: self.literal(),
                }],
            ),
            _ => DataRange::Datatype(self.iri().into()),
        }
    }
    fn list<T>(&mut self, mut f: impl FnMut(&mut Self) -> T) -> Vec<T> {
        (0..self.below(5)).map(|_| f(self)).collect()
    }
    fn class(&mut self, depth: u32) -> Ce {
        let variant = if depth == 0 { 0 } else { self.below(24) };
        let d = depth.saturating_sub(1);
        match variant {
            1 => Ce::ObjectIntersectionOf(self.list(|g| g.class(d))),
            2 => Ce::ObjectUnionOf(self.list(|g| g.class(d))),
            3 => Ce::ObjectComplementOf(Box::new(self.class(d))),
            4 => Ce::ObjectOneOf(self.list(Self::ind)),
            5 => Ce::ObjectSomeValuesFrom {
                ope: self.role(),
                bce: Box::new(self.class(d)),
            },
            6 => Ce::ObjectAllValuesFrom {
                ope: self.role(),
                bce: Box::new(self.class(d)),
            },
            7 => Ce::ObjectHasValue {
                ope: self.role(),
                i: self.ind(),
            },
            8 => Ce::ObjectHasSelf(self.role()),
            9 => Ce::ObjectMinCardinality {
                n: self.n(),
                ope: self.role(),
                bce: Box::new(self.class(d)),
            },
            10 => Ce::ObjectMaxCardinality {
                n: self.n(),
                ope: self.role(),
                bce: Box::new(self.class(d)),
            },
            11 => Ce::ObjectExactCardinality {
                n: self.n(),
                ope: self.role(),
                bce: Box::new(self.class(d)),
            },
            12 => Ce::DataSomeValuesFrom {
                dp: self.iri().into(),
                dr: self.range(),
            },
            13 => Ce::DataAllValuesFrom {
                dp: self.iri().into(),
                dr: self.range(),
            },
            14 => Ce::DataHasValue {
                dp: self.iri().into(),
                l: self.literal(),
            },
            15 => Ce::DataMinCardinality {
                n: self.n(),
                dp: self.iri().into(),
                dr: self.range(),
            },
            16 => Ce::DataMaxCardinality {
                n: self.n(),
                dp: self.iri().into(),
                dr: self.range(),
            },
            17 => Ce::DataExactCardinality {
                n: self.n(),
                dp: self.iri().into(),
                dr: self.range(),
            },
            _ => Ce::Class(self.iri().into()),
        }
    }
    fn annotation(&mut self) -> Annotation<A> {
        let av = match self.below(3) {
            0 => AnnotationValue::IRI(self.iri()),
            1 => AnnotationValue::AnonymousIndividual(AnonymousIndividual("b".into())),
            _ => AnnotationValue::Literal(self.literal()),
        };
        Annotation {
            ap: self.iri().into(),
            av,
            ann: AnnotationSet::default(),
        }
    }
    fn component(&mut self) -> Component<A> {
        match self.below(26) {
            0 => DeclareClass(self.iri().into()).into(),
            1 => DeclareNamedIndividual(self.iri().into()).into(),
            2..=5 => SubClassOf::new(self.class(3), self.class(3)).into(),
            6 => EquivalentClasses(self.list(|g| g.class(2))).into(),
            7 => DisjointClasses(self.list(|g| g.class(2))).into(),
            8 => SameIndividual(self.list(Self::ind)).into(),
            9 => DifferentIndividuals(self.list(Self::ind)).into(),
            10 | 11 => ClassAssertion::new(self.class(2), self.ind()).into(),
            12 | 13 => ObjectPropertyAssertion::new(self.role(), self.ind(), self.ind()).into(),
            14 | 15 => {
                DataPropertyAssertion::new(self.iri().into(), self.ind(), self.literal()).into()
            }
            16 | 17 => {
                let subject = if self.below(2) == 0 {
                    AnnotationSubject::IRI(self.iri())
                } else {
                    AnnotationSubject::AnonymousIndividual(AnonymousIndividual("b".into()))
                };
                AnnotationAssertion::new(subject, self.annotation()).into()
            }
            18 => DeclareObjectProperty(self.iri().into()).into(),
            19 => DisjointUnion(self.iri().into(), self.list(|g| g.class(1))).into(),
            20 => SubObjectPropertyOf::new(
                self.role(),
                SubObjectPropertyExpression::ObjectPropertyChain(self.list(Self::role)),
            )
            .into(),
            21 => ObjectPropertyDomain::new(self.role(), self.class(2)).into(),
            22 => TransitiveObjectProperty(self.role()).into(),
            23 => NegativeObjectPropertyAssertion::new(self.role(), self.ind(), self.ind()).into(),
            24 => Rule::new(vec![], vec![]).into(),
            _ => OntologyID {
                iri: Some(self.iri()),
                viri: None,
            }
            .into(),
        }
    }
    fn annotated(&mut self) -> AnnotatedComponent<A> {
        let component = self.component();
        let ann = (0..self.below(8).saturating_sub(5))
            .map(|_| self.annotation())
            .collect();
        AnnotatedComponent { component, ann }
    }
}

fn assert_same_order(input: &[AnnotatedComponent<A>], name_bits: u32) {
    let mut expected: Vec<_> = input.iter().collect();
    expected.sort_unstable();
    let mut got: Vec<_> = input.iter().collect();
    sort_with(&mut got, name_bits);
    assert_eq!(got.len(), expected.len());
    for (g, e) in got.iter().zip(&expected) {
        assert_eq!(g, e, "name_bits {name_bits}");
    }
}

/// Against the derived order. Wide names cut a key early; narrow ones let it hold more fields;
/// with two or three bits the names do not fit and the fallback runs.
#[test]
fn random_components_sort_as_by_their_ord() {
    for seed in 1..=60 {
        let mut g = Gen::new(seed);
        let mut input: Vec<_> = (0..400).map(|_| g.annotated()).collect();
        // Equal components at different addresses.
        input.extend_from_within(..40);
        for name_bits in [2, 3, 4, 7, 13, NAME_BITS] {
            assert_same_order(&input, name_bits);
        }
    }
}

/// Every pair by itself: one wrong field cannot hide behind the rest of a list.
#[test]
fn smaller_key_means_smaller_component() {
    let mut g = Gen::new(77);
    let input: Vec<_> = (0..700).map(|_| g.component()).collect();
    let mut names: Vec<&str> = NAMES.to_vec();
    names.push("b");
    names.sort_unstable();
    let rank = |s: &str| u32::try_from(names.binary_search(&s).unwrap()).unwrap();
    for bits in [4, 11, NAME_BITS] {
        let keys: Vec<u128> = input.iter().map(|c| code(c, bits, rank)).collect();
        let (mut decided, mut tied) = (0, 0);
        for (a, ka) in input.iter().zip(&keys) {
            for (b, kb) in input.iter().zip(&keys) {
                if ka == kb {
                    tied += 1;
                } else {
                    decided += 1;
                    assert_eq!(ka.cmp(kb), a.cmp(b), "{a:?}\n{b:?}");
                }
            }
        }
        assert!(
            decided > 20 * tied,
            "keys decide most pairs: {decided} {tied}"
        );
    }
}

/// The key writes `ComponentKind as u32` where the derived `Ord` compares variants.
#[test]
fn kinds_are_numbered_in_declaration_order() {
    let kinds = ComponentKind::all_kinds();
    assert!(kinds.len() <= 1 << KIND_BITS);
    for (i, k) in kinds.iter().enumerate() {
        assert_eq!(*k as usize, i);
    }
}

/// Lists against their proper prefixes, and an expression far deeper than a key.
#[test]
fn prefixes_and_deep_expressions() {
    let b = Build::new_rc();
    let c = |n: &str| Ce::Class(b.class(n));
    let mut input: Vec<Component<A>> = Vec::new();
    for names in [
        &["a"][..],
        &["a", "b"],
        &["a", "a"],
        &["b"],
        &[],
        &["a", "b", "a"],
    ] {
        let xs: Vec<Ce> = names.iter().map(|n| c(n)).collect();
        input.push(EquivalentClasses(xs.clone()).into());
        input.push(SubClassOf::new(Ce::ObjectUnionOf(xs.clone()), c("a")).into());
        input.push(SubClassOf::new(Ce::ObjectUnionOf(xs), c("b")).into());
    }
    for leaf in ["b", "a"] {
        let deep = (0..300).fold(c(leaf), |x, _| Ce::ObjectComplementOf(Box::new(x)));
        input.push(SubClassOf::new(deep, c("a")).into());
    }
    let input: Vec<AnnotatedComponent<A>> = input.into_iter().map(Into::into).collect();
    assert_same_order(&input, NAME_BITS);
    assert_same_order(&input, 1);
}
