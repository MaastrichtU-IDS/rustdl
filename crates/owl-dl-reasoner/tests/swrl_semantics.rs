//! The rule lowering against its definition: a rule is the conjunction of its ground
//! instances over the named individuals. `ground` writes each instance as one axiom about a
//! hub `u`-connected to every individual, with no shortcut; both forms must have the same
//! consistency, for the ontology as it is and with the negation of each possible answer.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Cursor;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read;
use horned_owl::model::RcStr;
use horned_owl::ontology::set::SetOntology;

const INDIVIDUALS: [&str; 3] = [":a", ":b", ":c"];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n as u64).unwrap()
    }
    fn pick<'a>(&mut self, xs: &[&'a str]) -> &'a str {
        xs[self.below(xs.len())]
    }
}

#[derive(Clone)]
enum Atom {
    Class(String, String),
    Role(&'static str, String, String),
    Same(String, String),
    Differ(String, String),
}

struct Rule {
    body: Vec<Atom>,
    head: Vec<Atom>,
}

fn class(g: &mut Rng) -> String {
    match g.below(8) {
        0 => "ObjectComplementOf(:A)".to_owned(),
        1 => "ObjectSomeValuesFrom(:r :B)".to_owned(),
        2 => "ObjectAllValuesFrom(:s :A)".to_owned(),
        _ => g.pick(&[":A", ":B", ":C"]).to_owned(),
    }
}

fn atom(g: &mut Rng, head: bool) -> Atom {
    let term = |g: &mut Rng| g.pick(&["?x", "?x", "?y", "?y", "?z", ":b"]).to_owned();
    match g.below(10) {
        0..=3 => Atom::Class(class(g), term(g)),
        4..=7 => Atom::Role(g.pick(&[":r", ":s", ":t"]), term(g), term(g)),
        8 => Atom::Same(term(g), term(g)),
        // In a body it switches the instance pruning off, so not too often.
        _ if head || g.below(3) == 0 => Atom::Differ(term(g), term(g)),
        _ => Atom::Class(":A".to_owned(), term(g)),
    }
}

fn terms(atoms: &[Atom]) -> BTreeSet<String> {
    atoms
        .iter()
        .flat_map(|a| match a {
            Atom::Class(_, t) => vec![t.clone()],
            Atom::Role(_, s, o) | Atom::Same(s, o) | Atom::Differ(s, o) => {
                vec![s.clone(), o.clone()]
            }
        })
        .filter(|t| t.starts_with('?'))
        .collect()
}

fn swrl(rule: &Rule) -> String {
    let t = |t: &str| {
        t.strip_prefix('?')
            .map_or(t.to_owned(), |v| format!("Variable(<urn:swrl:var#{v}>)"))
    };
    let atoms = |atoms: &[Atom]| {
        atoms.iter().fold(String::new(), |mut s, a| {
            let _ = match a {
                Atom::Class(c, x) => write!(s, "ClassAtom({c} {}) ", t(x)),
                Atom::Role(r, x, y) => write!(s, "ObjectPropertyAtom({r} {} {}) ", t(x), t(y)),
                Atom::Same(x, y) => write!(s, "SameIndividualAtom({} {}) ", t(x), t(y)),
                Atom::Differ(x, y) => write!(s, "DifferentIndividualsAtom({} {}) ", t(x), t(y)),
            };
            s
        })
    };
    format!(
        "DLSafeRule(Body({}) Head({}))\n",
        atoms(&rule.body),
        atoms(&rule.head)
    )
}

fn ground(rule: &Rule) -> String {
    let vars: Vec<String> = terms(&rule.body)
        .union(&terms(&rule.head))
        .cloned()
        .collect();
    let mut out = String::new();
    for n in 0..INDIVIDUALS.len().pow(u32::try_from(vars.len()).unwrap()) {
        let value = |t: &str| {
            vars.iter().position(|v| v == t).map_or(t.to_owned(), |i| {
                let digit = n / INDIVIDUALS.len().pow(u32::try_from(i).unwrap());
                INDIVIDUALS[digit % INDIVIDUALS.len()].to_owned()
            })
        };
        let says = |a: &Atom| {
            let (x, what) = match a {
                Atom::Class(c, x) => (x, c.clone()),
                Atom::Role(r, x, y) => (
                    x,
                    format!("ObjectSomeValuesFrom({r} ObjectOneOf({}))", value(y)),
                ),
                Atom::Same(x, y) => (x, format!("ObjectOneOf({})", value(y))),
                Atom::Differ(x, y) => (x, format!("ObjectComplementOf(ObjectOneOf({}))", value(y))),
            };
            format!(
                "ObjectSomeValuesFrom(:u ObjectIntersectionOf(owl:Thing ObjectOneOf({}) {what}))",
                value(x)
            )
        };
        let body: Vec<String> = rule.body.iter().map(says).collect();
        let head: Vec<String> = rule.head.iter().map(says).collect();
        let head = if head.is_empty() {
            "owl:Nothing".to_owned()
        } else {
            format!("ObjectIntersectionOf(owl:Thing :Hub {})", head.join(" "))
        };
        let _ = writeln!(
            out,
            "SubClassOf(ObjectIntersectionOf(ObjectOneOf(:a) :Hub {}) {head})",
            body.join(" ")
        );
    }
    out + "ClassAssertion(:Hub :a) ObjectPropertyAssertion(:u :a :a) \
           ObjectPropertyAssertion(:u :a :b) ObjectPropertyAssertion(:u :a :c)\n"
}

fn consistent(axioms: &str) -> bool {
    let text = format!(
        "Prefix(:=<http://e/>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Ontology(<http://e/o>\nDeclaration(NamedIndividual(:a)) Declaration(NamedIndividual(:b)) \
         Declaration(NamedIndividual(:c))\n{axioms})"
    );
    let onto: SetOntology<RcStr> = read(&mut Cursor::new(&text), ParserConfiguration::default())
        .unwrap_or_else(|e| panic!("{e:?}: {text}"))
        .0;
    owl_dl_reasoner::is_consistent(&onto).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[test]
fn a_rule_is_its_ground_instances() {
    let pool = [
        "SubClassOf(:A :B)",
        "DisjointClasses(:A :C)",
        "SubClassOf(:B ObjectSomeValuesFrom(:r :C))",
        "SubClassOf(:C ObjectUnionOf(:A :B))",
        "SubObjectPropertyOf(:r :s)",
        "SubObjectPropertyOf(ObjectInverseOf(:s) :t)",
        "TransitiveObjectProperty(:t)",
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t)",
        "FunctionalObjectProperty(:r)",
        "SymmetricObjectProperty(:s)",
        "SubClassOf(:C ObjectOneOf(:a :b))",
        "ObjectPropertyDomain(:t :A)",
        "ClassAssertion(:A :a)",
        "ClassAssertion(:C :b)",
        "ClassAssertion(ObjectUnionOf(:A :C) :c)",
        "ObjectPropertyAssertion(:r :a :b)",
        "ObjectPropertyAssertion(:s :b :c)",
        "ObjectPropertyAssertion(:t :c :a)",
        "ObjectPropertyAssertion(:r :a :c)",
        "DifferentIndividuals(:a :c)",
        "SameIndividual(:b :c)",
    ];
    let negated = [
        "",
        "ClassAssertion(ObjectComplementOf(:A) :b)",
        "ClassAssertion(ObjectComplementOf(:B) :c)",
        "NegativeObjectPropertyAssertion(:s :a :b)",
        "NegativeObjectPropertyAssertion(:t :b :a)",
        "ClassAssertion(ObjectComplementOf(:C) :a)",
        "NegativeObjectPropertyAssertion(:r :c :c)",
        "DifferentIndividuals(:a :b)",
    ];
    let (mut clashes, mut models) = (0, 0);
    for seed in 1..=42u64 {
        let mut g = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        let mut base = String::new();
        for _ in 0..7 + g.below(5) {
            let _ = writeln!(base, "{}", pool[g.below(pool.len())]);
        }
        let rules: Vec<Rule> = (0..=(1 + g.below(2)))
            .map(|_| Rule {
                body: (0..=(g.below(5) / 2))
                    .map(|_| atom(&mut g, false))
                    .collect(),
                head: (0..g.below(8).min(1) + g.below(5) / 4)
                    .map(|_| atom(&mut g, true))
                    .collect(),
            })
            .collect();
        let lowered: String = rules.iter().map(swrl).collect();
        let naive: String = rules.iter().map(ground).collect();
        for extra in negated {
            let expected = consistent(&format!("{base}{extra}\n{naive}"));
            let got = consistent(&format!("{base}{extra}\n{lowered}"));
            assert_eq!(got, expected, "seed {seed}:\n{base}{extra}\n{lowered}");
            // Only cases that the rules decide say anything.
            if expected {
                models += 1;
            } else if consistent(&format!("{base}{extra}")) {
                clashes += 1;
            }
        }
    }
    assert!(
        clashes >= 40 && models >= 40,
        "{clashes} clashes, {models} models"
    );
}
