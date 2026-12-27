//! The indexed checker against the direct one, on random axioms and mostly
//! wrong models. Both must give the same verdict and name the same axiom.
#![allow(clippy::many_single_char_names)]

use super::{
    BTreeMap, Model,
    tests::{key, parse},
};

pub(super) struct Rng(pub(super) u64);
impl Rng {
    pub(super) fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from((self.0 >> 20) % n as u64).unwrap_or(0)
    }
    fn pick<'a>(&mut self, from: &[&'a str]) -> &'a str {
        from[self.below(from.len())]
    }
    fn role(&mut self) -> String {
        let name = self.pick(&[
            ":p",
            ":q",
            ":inv",
            ":copy",
            ":sym",
            ":comp",
            ":none",
            ":missing",
            "owl:topObjectProperty",
            "owl:bottomObjectProperty",
        ]);
        // OWL allows an inverse of a named property only.
        if self.below(3) == 0 {
            format!("ObjectInverseOf({name})")
        } else {
            name.into()
        }
    }
    pub(super) fn person(&mut self) -> &'static str {
        self.pick(&[":a", ":b", ":c", ":d"])
    }
    /// Expression number `form`. Fillers nest up to `depth`.
    pub(super) fn expr(&mut self, form: usize, depth: usize, size: usize) -> String {
        if FORMS[form] == "Class" {
            const NAMES: [&str; 7] = [
                ":A",
                ":B",
                ":C",
                ":Empty",
                ":Missing",
                "owl:Thing",
                "owl:Nothing",
            ];
            return self.pick(&NAMES).into();
        }
        let (r, a) = (self.role(), self.person());
        let mut sub = || {
            let form = if depth == 0 {
                0
            } else {
                self.below(FORMS.len())
            };
            self.expr(form, depth.saturating_sub(1), size)
        };
        let (x, y) = (sub(), sub());
        let n = [0, 0, 1, 1, size - 1, size, size + 1, u32::MAX as usize][self.below(8)];
        let name = FORMS[form];
        match name {
            "ObjectIntersectionOf" | "ObjectUnionOf" => format!("{name}({x} {y})"),
            "ObjectComplementOf" => format!("{name}({x})"),
            "ObjectOneOf" => format!("{name}({a} {})", self.person()),
            "ObjectHasSelf" => format!("{name}({r})"),
            "ObjectHasValue" => format!("{name}({r} {a})"),
            "ObjectSomeValuesFrom" | "ObjectAllValuesFrom" => format!("{name}({r} {x})"),
            _ => format!("{name}({n} {r} {x})"),
        }
    }
    pub(super) fn axiom(&mut self, name: &str, size: usize) -> String {
        let mut any = || {
            let form = self.below(FORMS.len());
            self.expr(form, 1, size)
        };
        let (x, y, z) = (any(), any(), any());
        let (r, s, t) = (self.role(), self.role(), self.role());
        let (a, b, c) = (self.person(), self.person(), self.person());
        match name {
            "EquivalentClasses" | "DisjointClasses" if self.below(2) == 0 => {
                format!("{name}({x} {y} {z})")
            }
            "SubClassOf" | "EquivalentClasses" | "DisjointClasses" => format!("{name}({x} {y})"),
            "SameIndividual" | "DifferentIndividuals" if self.below(2) == 0 => {
                format!("{name}({a} {b} {c})")
            }
            "SameIndividual" | "DifferentIndividuals" => format!("{name}({a} {b})"),
            "ClassAssertion" => format!("{name}({x} {a})"),
            "ObjectPropertyAssertion" | "NegativeObjectPropertyAssertion" => {
                format!("{name}({r} {a} {b})")
            }
            "ObjectPropertyDomain" | "ObjectPropertyRange" => format!("{name}({r} {x})"),
            "SubObjectPropertyOf" | "EquivalentObjectProperties" => format!("{name}({r} {s})"),
            "Chain" => format!("SubObjectPropertyOf(ObjectPropertyChain({r} {s}) {t})"),
            "LongChain" => format!("SubObjectPropertyOf(ObjectPropertyChain({r} {s} :sym) {t})"),
            // The parser takes names only here.
            "InverseObjectProperties" => {
                const NAMES: [&str; 5] = [":p", ":q", ":inv", ":copy", ":sym"];
                format!("{name}({} {})", self.pick(&NAMES), self.pick(&NAMES))
            }
            _ => format!("{name}({r})"),
        }
    }
    fn model(&mut self, size: usize) -> Model {
        let mut m = Model {
            size,
            ..Model::default()
        };
        for name in ["A", "B", "C"] {
            // Out of 8, so empty and full extensions both occur.
            let density = [0, 1, 4, 8][self.below(4)];
            let members = (0..size).filter(|_| self.below(8) < density).collect();
            m.classes.insert(key(name), members);
        }
        m.classes.insert(key("Empty"), [].into());
        m.properties.insert(key("none"), [].into());
        // Related roles, so that role axioms hold often enough to matter.
        let [p, q] = [(); 2].map(|()| {
            let density = [0, 1, 2, 16, 32][self.below(5)];
            let pairs = (0..size).flat_map(|i| (0..size).map(move |j| (i, j)));
            pairs
                .filter(|_| self.below(32) < density)
                .collect::<Vec<_>>()
        });
        let inv: Vec<_> = p.iter().map(|&(i, j)| (j, i)).collect();
        let sym = [&p[..], &inv].concat();
        let comp = (p.iter())
            .flat_map(|&(i, j)| q.iter().filter(move |e| e.0 == j).map(move |e| (i, e.1)))
            .collect();
        for (name, edges) in [
            ("copy", p.clone()),
            ("p", p),
            ("q", q),
            ("inv", inv),
            ("sym", sym),
            ("comp", comp),
        ] {
            let mut edges: std::collections::BTreeSet<_> = edges.into_iter().collect();
            // One wrong pair, often at the last element.
            if self.below(4) == 0 {
                let e = [self.below(size), size - 1];
                let e = (e[self.below(2)], e[self.below(2)]);
                if !edges.remove(&e) {
                    edges.insert(e);
                }
            }
            m.properties.insert(key(name), edges);
        }
        for name in ["a", "b", "c", "d"] {
            if self.below(40) != 0 {
                let i = [self.below(size), size - 1, 0][self.below(3)];
                m.individuals.insert(key(name), i);
            }
        }
        m
    }
}

pub(super) const FORMS: [&str; 12] = [
    "Class",
    "ObjectIntersectionOf",
    "ObjectUnionOf",
    "ObjectComplementOf",
    "ObjectOneOf",
    "ObjectHasSelf",
    "ObjectHasValue",
    "ObjectSomeValuesFrom",
    "ObjectAllValuesFrom",
    "ObjectMinCardinality",
    "ObjectMaxCardinality",
    "ObjectExactCardinality",
];
pub(super) const AXIOMS: [&str; 18] = [
    "SubClassOf",
    "EquivalentClasses",
    "DisjointClasses",
    "SameIndividual",
    "DifferentIndividuals",
    "ClassAssertion",
    "ObjectPropertyAssertion",
    "NegativeObjectPropertyAssertion",
    "ObjectPropertyDomain",
    "ObjectPropertyRange",
    "SubObjectPropertyOf",
    "Chain",
    "LongChain",
    "EquivalentObjectProperties",
    "InverseObjectProperties",
    "SymmetricObjectProperty",
    "IrreflexiveObjectProperty",
    "TransitiveObjectProperty",
];

/// How often a kind of axiom held, failed or could not be evaluated.
type Tally = BTreeMap<String, [usize; 3]>;

fn compare(m: &Model, body: &str, query: &[String]) -> Result<(), String> {
    let onto = parse(body);
    let found = m.check(&onto, query);
    assert_eq!(found, m.check_direct(&onto, query), "{body}\n{m:?}");
    found
}
fn count(tally: &mut Tally, label: &str, body: &str, found: &Result<(), String>) {
    let slot = match found {
        Ok(()) => 0,
        Err(e) if e.ends_with("does not hold") => 1,
        Err(e) => {
            assert!(e.ends_with("cannot be evaluated"), "{e}");
            2
        }
    };
    tally.entry(label.into()).or_default()[slot] += 1;
    if body.contains("ObjectInverseOf") {
        tally.entry(format!("{label} inverse")).or_default()[slot] += 1;
    }
}

#[test]
fn indexed_checker_agrees_with_direct_checker() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut tally = Tally::new();
    let mut sets = [0; 3];
    let mut numbers = BTreeMap::new();
    for round in 0..400 {
        let size = [1, 2, 3, 7, 8, 9, 15, 16][round % 8];
        let m = rng.model(size);
        let mut bodies = vec![];
        for name in AXIOMS {
            let body = rng.axiom(name, size);
            count(&mut tally, name, &body, &compare(&m, &body, &[]));
            bodies.push(body);
        }
        for (form, name) in FORMS.iter().enumerate() {
            // The equivalence compares the whole extension with a random one.
            let (x, a) = (rng.expr(form, 2, size), rng.person());
            let body = format!("ClassAssertion({x} {a})");
            count(&mut tally, name, &body, &compare(&m, &body, &[]));
            bodies.push(body);
            let class = rng.pick(&[":A", ":Empty", "owl:Thing"]);
            compare(&m, &format!("EquivalentClasses({x} {class})"), &[]).ok();
            if let Some(rest) = x.strip_prefix(&format!("{name}("))
                && name.ends_with("Cardinality")
            {
                let n = rest.split(' ').next().and_then(|n| n.parse().ok());
                let n = match n {
                    Some(0) => "0",
                    Some(1) => "1",
                    Some(n) if n > size => "above",
                    Some(_) => "other",
                    None => panic!("{x}"),
                };
                *numbers.entry(format!("{name} {n}")).or_insert(0) += 1;
            }
        }
        // Several axioms: the first failure must be the same one. A smaller
        // set holds more often, and then the query decides.
        for len in [1, 2, 4, 12] {
            let body: Vec<_> = (0..len)
                .map(|_| bodies[rng.below(bodies.len())].as_str())
                .collect();
            let query = ["A", "B", "Empty", "Missing"].map(key);
            let from = rng.below(3);
            let query = &query[from..from + rng.below(3).min(4 - from)];
            sets[match compare(&m, &body.join(" "), query) {
                Ok(()) => 0,
                Err(e) if e == "no element answers the query" => 1,
                Err(_) => 2,
            }] += 1;
        }
    }
    // Run with --nocapture to see the counts.
    println!("{tally:#?}\nsets {sets:?}\nnumbers {numbers:?}");
    assert!(sets.iter().all(|&n| n >= 100), "{sets:?}");
    for name in AXIOMS.iter().chain(&FORMS) {
        let [held, failed, _] = tally[*name];
        assert!(held >= 30 && failed >= 30, "{name} {held} {failed}");
    }
    // Three restrictions with n = 0, 1, above the size, and in between.
    assert!(
        numbers.len() == 12 && numbers.values().all(|&n: &i32| n >= 20),
        "{numbers:?}"
    );
    let inverse = tally.iter().filter(|(name, _)| name.ends_with(" inverse"));
    let common = inverse.filter(|(_, n)| n[0] >= 20 && n[1] >= 20).count();
    assert!(common >= 20, "{common} {tally:#?}");
    // Needs an individual that the model leaves out.
    assert!(tally["SameIndividual"][2] >= 5);
}

/// Both refuse the same input before or while evaluating it.
#[test]
fn both_checkers_refuse_the_same_input() {
    // Bit sets hold 16 elements. No larger model may be read in part.
    for size in [0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, usize::MAX] {
        let last = size.saturating_sub(1);
        let mut m = Model {
            size,
            ..Model::default()
        };
        m.classes.insert(key("A"), [last].into());
        m.properties.insert(key("p"), [(last, last)].into());
        m.individuals.insert(key("a"), last);
        let body = "ClassAssertion(:A :a) ObjectPropertyAssertion(:p :a :a) ClassAssertion(ObjectMinCardinality(1 ObjectInverseOf(:p) :A) :a)";
        let found = compare(&m, body, &[key("A")]);
        if (1..=16).contains(&size) {
            assert_eq!(found, Ok(()));
            // One element past the domain, in each place it can occur.
            for change in [
                |m: &mut Model| m.classes.insert(key("A"), [m.size].into()).is_some(),
                |m: &mut Model| {
                    m.properties
                        .insert(key("p"), [(m.size, 0)].into())
                        .is_some()
                },
                |m: &mut Model| {
                    m.properties
                        .insert(key("p"), [(0, m.size)].into())
                        .is_some()
                },
                |m: &mut Model| m.individuals.insert(key("a"), m.size).is_some(),
            ] {
                let mut m = Model {
                    size,
                    classes: m.classes.clone(),
                    properties: m.properties.clone(),
                    individuals: m.individuals.clone(),
                };
                assert!(change(&mut m));
                let outside = format!("element {size} is outside size {size}");
                assert_eq!(compare(&m, body, &[]), Err(outside));
            }
        } else {
            assert_eq!(found, Err(format!("size {size} is not 1 through 16")));
        }
    }
    let mut m = Rng(1).model(3);
    m.individuals.insert(key("a"), 0);
    for (body, kind) in [
        ("FunctionalObjectProperty(:p)", "FunctionalObjectProperty"),
        ("AsymmetricObjectProperty(:p)", "AsymmetricObjectProperty"),
        (
            "DisjointObjectProperties(:p :q)",
            "DisjointObjectProperties",
        ),
        ("DisjointUnion(:A :B :C)", "DisjointUnion"),
        ("HasKey(:A (:p) ())", "HasKey"),
        ("Declaration(DataProperty(:d))", "DeclareDataProperty"),
        ("ClassAssertion(:A _:x)", "ClassAssertion"),
        (
            "SubClassOf(:Empty DataSomeValuesFrom(:d xsd:integer))",
            "SubClassOf",
        ),
        ("ClassAssertion(:A :unknown)", "ClassAssertion"),
        ("Declaration(NamedIndividual(:a))", ""),
    ] {
        let expected = if kind.is_empty() {
            Ok(())
        } else {
            Err(format!("{kind} cannot be evaluated"))
        };
        assert_eq!(compare(&m, body, &[]), expected, "{body}");
    }
}
