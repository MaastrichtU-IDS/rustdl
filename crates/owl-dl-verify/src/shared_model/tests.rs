//! Tests of the checker first: it is compared with the direct semantics on dense tables
//! ([`direct`]) at arbitrary candidates, not only at those the construction makes.
#![allow(clippy::cast_possible_truncation, clippy::unwrap_used)]

mod direct;
mod refusals;
mod reviewed;

use std::collections::BTreeSet;
use std::fmt::Write;

use horned_owl::io::ParserConfiguration;
use horned_owl::io::ofn::reader::read as read_ofn;
use horned_owl::model::{Component, RcStr};
use horned_owl::ontology::set::SetOntology;
use owl_dl_core::convert::convert_ontology;
use owl_dl_saturation::saturate;

use super::automata::{BuildError, Inclusion, RoleAutomata, Work};
use super::checker::{Candidate, CheckFailure, Checker, Edge, Refusal, verify_automata};
use super::construct::{Constructor, Way};
use super::rules::Rules;
use super::{Attempt, Cost, GaveUp, Limits, Nothing, Report, run, run_with};
use direct::Direct;

fn parse(body: &str) -> SetOntology<RcStr> {
    let text = format!(
        "Prefix(:=<urn:t#>)\nPrefix(owl:=<http://www.w3.org/2002/07/owl#>)\n\
         Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\nOntology(<urn:t>\n{body}\n)"
    );
    parse_document(&text)
}

fn parse_document(text: &str) -> SetOntology<RcStr> {
    let mut reader = std::io::Cursor::new(text);
    match read_ofn(&mut reader, ParserConfiguration::default()) {
        Ok((onto, _)) => onto,
        Err(e) => panic!("fixture does not parse: {e:?}\n{text}"),
    }
}

fn report(body: &str) -> Report {
    run(&parse(body), &Limits::default()).unwrap_or_else(|e| panic!("{e}\n{body}"))
}

impl Report {
    /// Whether `c` is certified satisfiable.
    fn certifies(&self, c: &str) -> bool {
        self.supers(c).is_some()
    }

    /// The possible superclasses of `c`, itself included.
    fn supers(&self, c: &str) -> Option<BTreeSet<&str>> {
        let iri = format!("urn:t#{c}");
        let i = self.classes.iter().position(|d| *d == iri)?;
        let v = self.certificate.supers(i as u32)?;
        let short = |d: &u32| self.classes[*d as usize].trim_start_matches("urn:t#");
        Some(v.iter().map(short).collect())
    }
}

/// xorshift64: a failure reproduces from its seed.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }

    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }

    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[self.below(v.len())]
    }

    fn role(&mut self, roles: usize) -> String {
        let r = self.below(roles);
        if self.chance(30) {
            format!("ObjectInverseOf(:r{r})")
        } else {
            format!(":r{r}")
        }
    }

    fn class(&mut self) -> String {
        match self.below(14) {
            0 => "owl:Thing".into(),
            1 => "owl:Nothing".into(),
            n => format!(":C{}", n % 6),
        }
    }

    fn expression(&mut self, depth: usize) -> String {
        const INDIVIDUALS: [&str; 4] = [":i0", ":i1", ":i3", ":i4"];
        if depth == 0 || self.chance(25) {
            return self.class();
        }
        let r = self.role(4);
        let (c, d) = (self.expression(depth - 1), self.expression(depth - 1));
        let n = self.below(4);
        match self.below(12) {
            0 => format!("ObjectIntersectionOf({c} {d})"),
            1 | 2 => format!("ObjectUnionOf({c} {d})"),
            3 => format!("ObjectComplementOf({c})"),
            4 | 5 => format!("ObjectSomeValuesFrom({r} {c})"),
            6 => format!("ObjectAllValuesFrom({r} {c})"),
            7 => format!("ObjectHasSelf({r})"),
            10 => {
                let some = &INDIVIDUALS[..=self.below(INDIVIDUALS.len())];
                format!("ObjectOneOf({})", some.join(" "))
            }
            8 => format!("ObjectMinCardinality({n} {r} {c})"),
            9 => format!("ObjectMaxCardinality({n} {r} {c})"),
            _ => format!("ObjectExactCardinality({n} {r} {c})"),
        }
    }

    /// Up to `max` role axioms over `:r0` … with the given number of roles.
    fn role_axioms(&mut self, roles: usize, max: usize) -> String {
        let mut out = String::new();
        for _ in 0..self.below(max + 1) {
            let (r, s) = (self.role(roles), self.role(roles));
            let (i, j) = (self.below(roles), self.below(roles));
            let _ = match self.below(10) {
                0..=2 => writeln!(out, "SubObjectPropertyOf({r} {s})"),
                3 => writeln!(out, "InverseObjectProperties(:r{i} :r{j})"),
                4 => writeln!(out, "SymmetricObjectProperty({r})"),
                5 => writeln!(out, "TransitiveObjectProperty({r})"),
                6 if self.chance(40) => writeln!(out, "ReflexiveObjectProperty({r})"),
                6 => writeln!(out, "EquivalentObjectProperties({r} {s})"),
                _ => {
                    let mut word = vec![s.clone(), self.role(roles)];
                    if self.chance(40) {
                        word.push(self.role(roles));
                    }
                    let sup = match self.below(4) {
                        0 => word[0].clone(),
                        1 => word[word.len() - 1].clone(),
                        _ => r,
                    };
                    let word = word.join(" ");
                    writeln!(
                        out,
                        "SubObjectPropertyOf(ObjectPropertyChain({word}) {sup})"
                    )
                }
            };
        }
        out
    }

    /// At most one axiom of every other kind, each with the given chance.
    fn axioms(&mut self, percent: usize) -> String {
        const KINDS: [&str; 15] = [
            "SubClassOf(C D)",
            "EquivalentClasses(C D E)",
            "DisjointClasses(C D E)",
            "DisjointUnion(:C0 C D)",
            "ObjectPropertyDomain(R C)",
            "ObjectPropertyRange(R C)",
            "FunctionalObjectProperty(R)",
            "InverseFunctionalObjectProperty(R)",
            "IrreflexiveObjectProperty(R)",
            "AsymmetricObjectProperty(R)",
            "DisjointObjectProperties(R S)",
            "ClassAssertion(C I)",
            "ObjectPropertyAssertion(R I J)",
            "NegativeObjectPropertyAssertion(R I J)",
            "DifferentIndividuals(I J)",
        ];
        let mut out = String::new();
        for kind in KINDS {
            if !self.chance(percent) {
                continue;
            }
            for (i, part) in kind.split_inclusive(['(', ' ', ')']).enumerate() {
                let (name, end) = part.split_at(part.len() - 1);
                let name = match name {
                    "C" | "D" | "E" => self.expression(2),
                    "R" | "S" => self.role(4),
                    "I" | "J" => self.pick(&[":i0", ":i1", "_:i2"]).into(),
                    name => {
                        debug_assert!(i < 2);
                        name.to_owned()
                    }
                };
                out += &name;
                out += end;
            }
            out.push('\n');
        }
        if self.chance(percent) {
            out += &self.rule();
        }
        out
    }

    fn rule(&mut self) -> String {
        let atoms = |rng: &mut Self, max: usize| {
            let mut out = String::new();
            for _ in 0..rng.below(max + 1) {
                let term = |rng: &mut Self| match rng.below(8) {
                    0 => ":i0".to_owned(),
                    1 => rng.pick(&["_:i2", ":i1"]).to_owned(),
                    n => format!("Variable(<urn:swrl:var#{}>)", ["x", "y", "z"][n % 3]),
                };
                let (x, y) = (term(rng), term(rng));
                let (c, r) = (rng.expression(1), rng.role(4));
                let _ = match rng.below(8) {
                    0..=2 => write!(out, "ClassAtom({c} {x}) "),
                    3 => write!(out, "SameIndividualAtom({x} {y}) "),
                    4 => write!(out, "DifferentIndividualsAtom({x} {y}) "),
                    _ => write!(out, "ObjectPropertyAtom({r} {x} {y}) "),
                };
            }
            out
        };
        let (body, head) = (atoms(self, 3), atoms(self, 2));
        let declared = self.pick(&["", "Declaration(NamedIndividual(:i1))\n"]);
        format!("{declared}DLSafeRule(Body({body}) Head({head}))\n")
    }

    fn candidate(&mut self, n: usize) -> Candidate {
        let labels = (0..n)
            .map(|_| (0..6).filter(|_| self.chance(40)).collect())
            .collect();
        let edges = (0..self.below(2 * n + 1))
            .map(|_| Edge {
                from: self.below(n) as u32,
                role: self.below(4) as u32,
                inverse: self.chance(30),
                to: self.below(n) as u32,
            })
            .collect();
        Candidate {
            classes: (0..6).map(|c| format!("urn:t#C{c}")).collect(),
            roles: (0..4).map(|r| format!("urn:t#r{r}")).collect(),
            labels,
            edges,
            individuals: ["urn:t#i0", "urn:t#i1", "urn:t#i3", "urn:t#i4", "_:i2"]
                .map(|i| (i.to_owned(), self.below(n) as u32))
                .to_vec(),
        }
    }
}

fn kind(c: &Component<RcStr>) -> &'static str {
    match c {
        Component::SubClassOf(_) => "SubClassOf",
        Component::EquivalentClasses(_) => "EquivalentClasses",
        Component::DisjointClasses(_) => "DisjointClasses",
        Component::DisjointUnion(_) => "DisjointUnion",
        Component::ObjectPropertyDomain(_) => "ObjectPropertyDomain",
        Component::ObjectPropertyRange(_) => "ObjectPropertyRange",
        Component::FunctionalObjectProperty(_) => "FunctionalObjectProperty",
        Component::InverseFunctionalObjectProperty(_) => "InverseFunctionalObjectProperty",
        Component::IrreflexiveObjectProperty(_) => "IrreflexiveObjectProperty",
        Component::AsymmetricObjectProperty(_) => "AsymmetricObjectProperty",
        Component::DisjointObjectProperties(_) => "DisjointObjectProperties",
        Component::ClassAssertion(_) => "ClassAssertion",
        Component::ObjectPropertyAssertion(_) => "ObjectPropertyAssertion",
        Component::NegativeObjectPropertyAssertion(_) => "NegativeObjectPropertyAssertion",
        Component::DifferentIndividuals(_) => "DifferentIndividuals",
        Component::Rule(_) => "DLSafeRule",
        _ => "other",
    }
}

/// Which kinds of axioms fail, on random ontologies at random candidates.
#[test]
fn violated_axioms_agree_with_the_direct_semantics() {
    let mut rng = Rng(0x5eed_0001);
    let (mut used, mut refused) = (0, 0);
    let mut seen: BTreeSet<(&str, bool)> = BTreeSet::new();
    for _ in 0..4_000 {
        let body = rng.role_axioms(4, 4) + &rng.axioms(30);
        let onto = parse(&body);
        let Ok(checker) = Checker::new(&onto) else {
            refused += 1;
            continue;
        };
        used += 1;
        for _ in 0..3 {
            let n = 1 + rng.below(5);
            let candidate = rng.candidate(n);
            let got = checker.failing(&candidate).unwrap().0;
            let direct = Direct::new(&onto, &candidate);
            let mut want = BTreeSet::new();
            for c in &onto {
                let holds = direct.holds(&c.component);
                seen.insert((kind(&c.component), holds));
                if !holds {
                    want.insert(kind(&c.component));
                }
            }
            assert_eq!(got, want, "{body}\n{candidate:?}");
        }
    }
    assert!(used > 1_500, "used {used}, refused {refused}");
    // Every kind was seen to hold and to fail.
    assert_eq!(
        seen.iter().filter(|z| z.0 != "other").count(),
        32,
        "{seen:?}"
    );
}

/// The whole extension of random class expressions, also across machine-word sizes.
#[test]
fn extensions_agree_with_the_direct_semantics() {
    let mut rng = Rng(0x5eed_0002);
    let mut used = 0;
    for i in 0..3_000 {
        let c = rng.expression(3);
        let roles = rng.role_axioms(4, 3);
        let onto = parse(&format!("{roles}SubClassOf({c} owl:Nothing)"));
        let Ok(checker) = Checker::new(&onto) else {
            continue;
        };
        used += 1;
        let n = match i % 40 {
            0 => [63, 64, 65][rng.below(3)],
            _ => 1 + rng.below(7),
        };
        let candidate = rng.candidate(n);
        let direct = Direct::new(&onto, &candidate);
        let want = onto
            .iter()
            .find_map(|c| match &c.component {
                Component::SubClassOf(ax) => Some(direct.extension(&ax.sub)),
                _ => None,
            })
            .unwrap();
        let got = checker.failing(&candidate).unwrap().1;
        assert_eq!(got, want, "{roles}{c}\n{candidate:?}");
    }
    assert!(used > 1_200, "{used}");
}

// ---- role automata ----

/// Random inclusions over `roles` named roles.
fn random_inclusions(rng: &mut Rng, roles: usize) -> Vec<Inclusion> {
    let mut out: Vec<Inclusion> = Vec::new();
    let any = |rng: &mut Rng| rng.below(2 * roles) as u32;
    for _ in 0..rng.below(7) {
        let (r, s) = (any(rng), any(rng));
        match rng.below(12) {
            0..=2 => out.push((vec![r], s)),
            3 => out.push((vec![r], r ^ 1)),
            4 | 5 => out.push((vec![r, r], r)),
            6 => {
                out.push((vec![r], s));
                out.push((vec![s], r));
            }
            7 if rng.chance(40) => out.push((vec![], r)),
            _ => {
                let mut word: Vec<u32> = (0..2 + rng.below(2)).map(|_| any(rng)).collect();
                let last = word.len() - 1;
                match rng.below(4) {
                    0 => word[0] = s,
                    1 => word[last] = s,
                    _ => {}
                }
                out.push((word, s));
            }
        }
    }
    out
}

/// The least relations over `edges`, by signed role.
fn least(n: usize, roles: usize, edges: &[(usize, u32, usize)], inc: &[Inclusion]) -> Vec<bool> {
    let at = |r: u32, x: usize, y: usize| (r as usize * n + x) * n + y;
    let mut rel = vec![false; 2 * roles * n * n];
    let add = |rel: &mut Vec<bool>, r: u32, x: usize, y: usize| {
        let new = !rel[at(r, x, y)];
        rel[at(r, x, y)] = true;
        rel[at(r ^ 1, y, x)] = true;
        new
    };
    for &(x, r, y) in edges {
        add(&mut rel, r, x, y);
    }
    loop {
        let mut changed = false;
        for (word, sup) in inc {
            for x in 0..n {
                let mut ends = vec![false; n];
                ends[x] = true;
                for &r in word {
                    ends = (0..n)
                        .map(|z| (0..n).any(|y| ends[y] && rel[at(r, y, z)]))
                        .collect();
                }
                for y in (0..n).filter(|&y| ends[y]) {
                    changed |= add(&mut rel, *sup, x, y);
                }
            }
        }
        if !changed {
            return rel;
        }
    }
}

/// The targets of walks from `x` that spell a word of role `r`.
fn walk(m: &RoleAutomata, edges: &[(usize, u32, usize)], n: usize, r: u32, x: usize) -> Vec<bool> {
    let start = m.start[m.of(r) as usize];
    let mut seen = BTreeSet::from([(x, start)]);
    let mut stack = vec![(x, start)];
    while let Some((y, q)) = stack.pop() {
        for &(a, s, b) in edges {
            for (a, s, b) in [(a, s, b), (b, s ^ 1, a)] {
                for &(l, p) in &m.next[q as usize] {
                    if a == y && l == m.of(s) && seen.insert((b, p)) {
                        stack.push((b, p));
                    }
                }
            }
        }
    }
    let mut out = vec![false; n];
    for (y, q) in seen {
        out[y] |= m.accepts[q as usize];
    }
    out
}

/// The automata give the least relations closed under random role axioms, with inverse,
/// symmetric, transitive and reflexive roles and chains with inverses on both sides; and the
/// checker's language tests accept them.
#[test]
fn role_automata_agree_with_materialised_roles() {
    const ROLES: usize = 4;
    let mut rng = Rng(0x5eed_0003);
    let (mut built, mut irregular, mut related) = (0, 0, 0);
    for _ in 0..4_000 {
        let inclusions = random_inclusions(&mut rng, ROLES);
        let m = match RoleAutomata::build(ROLES, &inclusions) {
            Ok(m) => m,
            Err(e) => {
                assert_eq!(e, BuildError::Irregular);
                irregular += 1;
                continue;
            }
        };
        built += 1;
        for (word, sup) in &inclusions {
            let word: Vec<u32> = word.iter().map(|&r| m.of(r)).collect();
            assert!(
                m.contains(&word, m.of(*sup), &mut Work::full()).unwrap(),
                "{inclusions:?}"
            );
        }
        assert!((0..m.letters() as u32).all(|a| m.mirrored(a, &mut Work::full()).unwrap()));
        for _ in 0..3 {
            let n = 1 + rng.below(5);
            let edges: Vec<(usize, u32, usize)> = (0..rng.below(8))
                .map(|_| (rng.below(n), rng.below(2 * ROLES) as u32, rng.below(n)))
                .collect();
            let rel = least(n, ROLES, &edges, &inclusions);
            for r in 0..2 * ROLES as u32 {
                for x in 0..n {
                    let from = (r as usize * n + x) * n;
                    let want = &rel[from..from + n];
                    related += want.iter().filter(|z| **z).count();
                    let got = walk(&m, &edges, n, r, x);
                    assert_eq!(got, want, "{inclusions:?} {edges:?} role {r} from {x}");
                }
            }
        }
    }
    assert!(built > 1_500 && irregular > 200 && related > 50_000);
}

/// The tests that make the automata trustworthy do fail on wrong automata: whatever
/// transition or accepting state is taken away or added, a wrong relation is never accepted.
#[test]
fn damaged_automata_are_never_accepted_with_a_wrong_closure() {
    const ROLES: usize = 3;
    let mut rng = Rng(0x5eed_0004);
    let (mut rejected, mut harmless) = (0, 0);
    for _ in 0..6_000 {
        let inclusions = random_inclusions(&mut rng, ROLES);
        let Ok(mut automata) = RoleAutomata::build(ROLES, &inclusions) else {
            continue;
        };
        let q = rng.below(automata.next.len());
        if rng.chance(50) {
            automata.accepts[q] = !automata.accepts[q];
        } else if automata.next[q].is_empty() {
            continue;
        } else {
            let i = rng.below(automata.next[q].len());
            let (l, p) = automata.next[q].remove(i);
            automata.prev[p as usize].retain(|z| *z != (l, q as u32));
        }
        let named: Vec<_> = inclusions
            .iter()
            .map(|z| (z.clone(), "inclusion"))
            .collect();
        let accepted = verify_automata(&automata, &named).is_ok();
        if !accepted {
            rejected += 1;
            continue;
        }
        harmless += 1;
        // Not the least relations any more, perhaps, but closed under every axiom.
        let n = 4;
        let edges: Vec<(usize, u32, usize)> = (0..6)
            .map(|_| (rng.below(n), rng.below(2 * ROLES) as u32, rng.below(n)))
            .collect();
        let rel = |r: u32| -> Vec<Vec<bool>> {
            (0..n).map(|x| walk(&automata, &edges, n, r, x)).collect()
        };
        for r in 0..ROLES as u32 {
            let (r, inverse) = (rel(2 * r), rel(2 * r + 1));
            assert!((0..n).all(|x| (0..n).all(|y| r[x][y] == inverse[y][x])));
        }
        for (word, sup) in &inclusions {
            let sup = rel(*sup);
            for (x, sup) in sup.iter().enumerate() {
                let mut ends: Vec<bool> = (0..n).map(|y| x == y).collect();
                for &r in word {
                    let r = rel(r);
                    ends = (0..n).map(|z| (0..n).any(|y| ends[y] && r[y][z])).collect();
                }
                assert!((0..n).all(|y| !ends[y] || sup[y]), "{inclusions:?}");
            }
        }
    }
    assert!(rejected > 1_000 && harmless > 100, "{rejected} {harmless}");
}

#[test]
fn a_wrong_inverse_letter_is_refused() {
    let mut m = RoleAutomata::build(1, &[]).expect("a regular hierarchy");
    assert_eq!(verify_automata(&m, &[]), Ok(()));
    let r = m.of(0);
    m.inverse[r as usize] = r;
    let refusal = Refusal::AutomataDisagree("letters");
    assert_eq!(verify_automata(&m, &[]), Err(refusal));
}

#[test]
fn irregular_hierarchies_are_refused() {
    for body in [
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) \
         SubObjectPropertyOf(ObjectPropertyChain(:t :u) :s)",
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s :r) :r)",
        "SubObjectPropertyOf(ObjectPropertyChain(:r :s) :t) SubObjectPropertyOf(:t :s)",
        "SubObjectPropertyOf(ObjectPropertyChain(:p :r :q) :r)",
        "SubObjectPropertyOf(ObjectPropertyChain(:s :s) :r) \
         SubObjectPropertyOf(ObjectPropertyChain(:r :r) :s)",
        "SubObjectPropertyOf(ObjectPropertyChain(ObjectInverseOf(:r) :s) :r)",
    ] {
        let onto = parse(&format!("Declaration(Class(:A)) {body}"));
        assert_eq!(
            Checker::new(&onto).unwrap_err(),
            Refusal::IrregularRoles,
            "{body}"
        );
    }
}

// ---- construction and checker together ----

/// The candidates of both orders of choice.
fn candidates(onto: &SetOntology<RcStr>, limits: &Limits) -> Vec<Candidate> {
    let reversed = Way {
        reverse: true,
        ..Way::default()
    };
    candidates_of(onto, limits, &[Way::default(), reversed])
}

fn candidates_of(onto: &SetOntology<RcStr>, limits: &Limits, ways: &[Way]) -> Vec<Candidate> {
    let internal = convert_ontology(onto).unwrap();
    let closure = saturate(&internal);
    let mut cost = Cost::default();
    let Ok(checker) = Checker::new(onto) else {
        return Vec::new();
    };
    let roles = internal.vocabulary.roles().map(|(_, iri)| iri);
    let Ok(rules) = Rules::new(&internal, &closure, checker.automata(roles), true) else {
        return Vec::new();
    };
    let classes: Vec<u32> = internal
        .vocabulary
        .classes()
        .filter(|z| !closure.is_unsatisfiable(z.0))
        .map(|z| z.0.index())
        .collect();
    let names = checker.individuals();
    let constructor = Constructor::new(&internal, &rules, &classes, names, limits, &mut cost);
    let Ok(constructor) = constructor else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for &way in ways {
        let _ = constructor.build(way, true, &mut cost, |c| {
            out.push(c);
            Some(Vec::new())
        });
    }
    out
}

fn random_ontology(rng: &mut Rng) -> String {
    let mut body = String::new();
    for c in 0..6 {
        let _ = writeln!(body, "Declaration(Class(:C{c}))");
    }
    body += &rng.role_axioms(4, 2);
    for _ in 0..rng.below(6) {
        let c = rng.below(6);
        let d = rng.expression(2);
        let _ = match rng.below(4) {
            0 => writeln!(body, "EquivalentClasses(:C{c} {d})"),
            _ => writeln!(body, "SubClassOf(:C{c} {d})"),
        };
    }
    body + &rng.axioms(12)
}

/// Every model behind a certificate satisfies every axiom of the source by the direct
/// semantics, and its labels are what the certificate says. Damaged candidates too.
#[test]
fn final_models_satisfy_the_source_by_the_direct_semantics() {
    let mut rng = Rng(0x5eed_0005);
    let (mut models, mut shrunk) = (0, 0);
    for _ in 0..2_500 {
        let body = random_ontology(&mut rng);
        let onto = parse(&body);
        let Ok(checker) = Checker::new(&onto) else {
            continue;
        };
        for mut candidate in candidates(&onto, &Limits::default()) {
            if candidate.labels.is_empty() || candidate.labels.len() > 40 {
                continue;
            }
            if rng.chance(60) {
                damage(&mut rng, &mut candidate);
            }
            let Ok(model) = checker.final_model(&candidate) else {
                continue;
            };
            shrunk += usize::from(model.labels.len() < candidate.labels.len());
            if model.labels.is_empty() {
                continue;
            }
            models += 1;
            let direct = Direct::new(&onto, &model);
            for c in &onto {
                assert!(
                    direct.holds(&c.component),
                    "{:?}\n{body}\n{model:?}",
                    c.component
                );
            }
            let certificate = checker.certify(&candidate, u64::MAX, usize::MAX).unwrap();
            for c in 0..checker.classes().len() as u32 {
                let with = |c: &u32| model.labels.iter().filter(|l| l.contains(c)).count();
                let supers = certificate.supers(c);
                assert_eq!(supers.is_some(), with(&c) > 0);
                for d in 0..checker.classes().len() as u32 {
                    let witness = model
                        .labels
                        .iter()
                        .any(|l| l.contains(&c) && !l.contains(&d));
                    assert_eq!(supers.is_some_and(|v| !v.contains(&d)), witness);
                }
            }
        }
    }
    assert!(models > 1_000 && shrunk > 100, "{models} {shrunk}");
}

/// The checker trusts nothing about a candidate: lists of random length with repeated,
/// unknown and missing names and indices out of range. It never panics, and what it accepts
/// is a model by the direct semantics that shows what the certificate says.
#[test]
fn random_garbage_is_refused_or_a_model() {
    let mut rng = Rng(0x5eed_0007);
    let (mut malformed, mut models) = (0, 0);
    for _ in 0..6_000 {
        let body = match rng.below(3) {
            0 => random_ontology(&mut rng),
            _ => rng.role_axioms(4, 2) + &rng.axioms(6),
        };
        let onto = parse(&body);
        let Ok(checker) = Checker::new(&onto) else {
            continue;
        };
        for _ in 0..4 {
            let candidate = garbage(&mut rng);
            let model = match checker.final_model(&candidate) {
                Ok(model) => model,
                Err(e) => {
                    malformed += usize::from(matches!(e, CheckFailure::Malformed(_)));
                    assert_eq!(checker.certify(&candidate, u64::MAX, usize::MAX), Err(e));
                    continue;
                }
            };
            let certificate = checker.certify(&candidate, u64::MAX, usize::MAX).unwrap();
            if model.labels.is_empty() {
                assert_eq!(certificate.certified(), 0);
                continue;
            }
            models += 1;
            let direct = Direct::new(&onto, &model);
            for c in &onto {
                let holds = direct.holds(&c.component);
                assert!(holds, "{:?}\n{body}\n{candidate:?}", c.component);
            }
            for c in 0..checker.classes().len() as u32 {
                for d in 0..checker.classes().len() as u32 {
                    let mut labels = model.labels.iter();
                    let witness = labels.any(|l| l.contains(&c) && !l.contains(&d));
                    let refuted = certificate.supers(c).is_some_and(|v| !v.contains(&d));
                    assert_eq!(refuted, witness, "{body}\n{candidate:?}");
                }
            }
        }
    }
    assert!(malformed > 5_000 && models > 2_000, "{malformed} {models}");
}

fn garbage(rng: &mut Rng) -> Candidate {
    let n = rng.below(5);
    // Mostly in range, else just outside or anything.
    let index = |rng: &mut Rng, n: usize| match rng.below(60) {
        0 => n as u32 + rng.below(3) as u32,
        1 => rng.0 as u32,
        _ => rng.below(n.max(1)) as u32,
    };
    let names = |rng: &mut Rng, all: &[&str]| -> Vec<String> {
        (0..rng.below(9))
            .map(|_| rng.pick(all).to_owned())
            .collect()
    };
    let classes = [
        "urn:t#C0",
        "urn:t#C1",
        "urn:t#C2",
        "urn:t#C3",
        "urn:t#C4",
        "urn:t#C5",
        "urn:t#X",
        "",
        "http://www.w3.org/2002/07/owl#Thing",
        "http://www.w3.org/2002/07/owl#Nothing",
    ];
    let classes = names(rng, &classes);
    let roles = names(
        rng,
        &["urn:t#r0", "urn:t#r1", "urn:t#r2", "urn:t#r3", "urn:t#C0"],
    );
    let labels = (0..n)
        .map(|_| {
            (0..rng.below(2 * classes.len() + 1))
                .map(|_| index(rng, classes.len()))
                .collect()
        })
        .collect();
    let edges = (0..rng.below(2 * n + 1))
        .map(|_| Edge {
            from: index(rng, n),
            role: index(rng, roles.len()),
            inverse: rng.chance(30),
            to: index(rng, n),
        })
        .collect();
    let mut individuals = Vec::new();
    for _ in 0..rng.below(7) {
        let name = rng.pick(&["urn:t#i0", "urn:t#i1", "_:i2", "urn:t#other"]);
        individuals.push((name.to_owned(), index(rng, n)));
    }
    Candidate {
        classes,
        roles,
        labels,
        edges,
        individuals,
    }
}

/// Change one label or edge.
fn damage(rng: &mut Rng, c: &mut Candidate) {
    let n = c.labels.len();
    let e = rng.below(n);
    match rng.below(4) {
        0 if !c.edges.is_empty() => {
            let i = rng.below(c.edges.len());
            c.edges.remove(i);
        }
        1 if !c.labels[e].is_empty() => {
            let i = rng.below(c.labels[e].len());
            c.labels[e].remove(i);
        }
        2 if !c.roles.is_empty() => c.edges.push(Edge {
            from: e as u32,
            role: rng.below(c.roles.len()) as u32,
            inverse: rng.chance(50),
            to: rng.below(n) as u32,
        }),
        _ => {
            let class = rng.below(c.classes.len()) as u32;
            if !c.labels[e].contains(&class) {
                c.labels[e].push(class);
            }
        }
    }
}

/// What a run certifies is never contradicted by the closure or by rustdl's classifier, and
/// it certifies most of what is satisfiable.
#[test]
fn certificates_agree_with_the_classifier() {
    let mut rng = Rng(0x5eed_0006);
    let (mut certified, mut satisfiable, mut refuted) = (0, 0, 0);
    for _ in 0..200 {
        let body = random_ontology(&mut rng);
        let onto = parse(&body);
        let Ok(report) = run(&onto, &Limits::default()) else {
            continue;
        };
        assert_eq!(report.contradictions, [], "{body}");
        // A short budget: what the classifier does claim is claimed as proved.
        let budget = std::time::Duration::from_millis(20);
        let known = owl_dl_reasoner::classify_with_timeout(&onto, budget).unwrap();
        for (i, c) in (0u32..).zip(&report.classes) {
            let unsatisfiable = known.is_subclass(c, "http://www.w3.org/2002/07/owl#Nothing");
            satisfiable += usize::from(!unsatisfiable);
            let Some(supers) = report.certificate.supers(i) else {
                continue;
            };
            certified += 1;
            assert!(!unsatisfiable, "{c} is unsatisfiable\n{body}");
            for (j, d) in (0u32..).zip(&report.classes) {
                if supers.contains(&j) {
                    continue;
                }
                refuted += 1;
                assert!(!known.is_subclass(c, d), "{c} below {d}\n{body}");
            }
        }
    }
    println!("certified {certified} of {satisfiable}, refuted {refuted}");
    assert!(certified * 10 > satisfiable * 7 && refuted > 2_000);
}

/// Without alternatives and counting, the labels are the entailed ones: nothing is open.
#[test]
fn horn_ontologies_are_decided_completely() {
    let r = report(
        "TransitiveObjectProperty(:p) InverseObjectProperties(:p :q)
         SubObjectPropertyOf(ObjectPropertyChain(:r :p) :r)
         SubClassOf(:A ObjectSomeValuesFrom(:p :B)) SubClassOf(:B ObjectSomeValuesFrom(:p :C))
         SubClassOf(ObjectSomeValuesFrom(:p :C) :D) SubClassOf(ObjectSomeValuesFrom(:q :A) :E)
         SubClassOf(:F ObjectSomeValuesFrom(:p :B)) SubClassOf(:G ObjectSomeValuesFrom(:r :A))
         SubClassOf(ObjectSomeValuesFrom(:r :C) :H) SubClassOf(:A ObjectAllValuesFrom(:p :K))
         DisjointClasses(:E :F) DisjointClasses(:K :F)",
    );
    assert!(r.open.values().all(Vec::is_empty), "{r:?}");
    assert_eq!(r.certificate.certified(), 9);
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A", "D"])));
    assert_eq!(r.supers("G"), Some(BTreeSet::from(["G", "H"])));
    // `B` under `A` is told more than `B` under `F`; both live in one model.
    assert_eq!(r.supers("B"), Some(BTreeSet::from(["B", "D"])));
}

#[test]
fn both_orders_of_choice_are_combined() {
    let r = report("SubClassOf(:A ObjectUnionOf(:B :C))");
    assert_eq!(
        r.supers("A"),
        Some(BTreeSet::from(["A"])),
        "B in one, C in the other"
    );
    assert_eq!(r.attempts, [Attempt::Checked, Attempt::Checked]);
}

#[test]
fn a_choice_that_clashes_later_is_revised() {
    // Either order meets a bad alternative that no single step of lookahead shows.
    let r = report(
        "SubClassOf(:A ObjectUnionOf(:B :C :D)) DisjointClasses(:X :Y)
         SubClassOf(:B ObjectSomeValuesFrom(:r ObjectIntersectionOf(:X :Y1)))
         SubClassOf(:D ObjectSomeValuesFrom(:r ObjectIntersectionOf(:X :Y2)))
         SubClassOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:Y1)))
         SubClassOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:Y2)))",
    );
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A", "C"])));
}

#[test]
fn functional_roles_merge_successors() {
    let r = report(
        "FunctionalObjectProperty(:f) SubObjectPropertyOf(:g :f)
         SubClassOf(:A ObjectSomeValuesFrom(:f :B)) SubClassOf(:A ObjectSomeValuesFrom(:g :C))
         SubClassOf(ObjectIntersectionOf(:B :C) :D)
         SubClassOf(ObjectSomeValuesFrom(:g :D) :E)
         SubClassOf(:K ObjectMinCardinality(3 :h :B)) SubClassOf(:K ObjectMaxCardinality(3 :h :B))",
    );
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A", "E"])));
    assert!(r.certifies("K"));
}

// ---- individuals ----

#[test]
fn individuals_are_elements_of_the_model() {
    let r = report(
        "ClassAssertion(:A :i) ObjectPropertyAssertion(:r :i :j) TransitiveObjectProperty(:r)
         ObjectPropertyAssertion(ObjectInverseOf(:r) _:k :j) DifferentIndividuals(:i :j _:k)
         NegativeObjectPropertyAssertion(:r :j :i) SubClassOf(ObjectSomeValuesFrom(:r :B) :C)
         ClassAssertion(:B _:k) ClassAssertion(ObjectSomeValuesFrom(:r :D) :j)
         SubClassOf(:X :Y)",
    );
    // `:i` is in `A` and `C`; the element of the class `A` itself is not.
    assert_eq!(r.supers("A"), Some(BTreeSet::from(["A"])));
    assert_eq!(r.supers("X"), Some(BTreeSet::from(["X", "Y"])));
}

#[test]
fn an_unsatisfiable_individual_voids_every_certificate() {
    for body in [
        // Without a choice, and with one.
        "ClassAssertion(:A :i) ClassAssertion(:B :i) DisjointClasses(:A :B)",
        "ClassAssertion(ObjectMinCardinality(2 :r :A) :i) FunctionalObjectProperty(:r)",
        "ObjectPropertyAssertion(:r :i :j) NegativeObjectPropertyAssertion(:s :i :j) \
         SubObjectPropertyOf(:r :s)",
        "ObjectPropertyAssertion(:r :i :j) ObjectPropertyAssertion(:r :i :k) \
         FunctionalObjectProperty(:r) DifferentIndividuals(:j :k)",
    ] {
        let onto = parse(&format!("{body} SubClassOf(:X :Y)"));
        let got = run(&onto, &Limits::default());
        assert!(
            matches!(got, Err(Nothing::NoModel(_) | Nothing::Inconsistent)),
            "{got:?}"
        );
    }
}

#[test]
fn a_candidate_without_an_individual_is_refused() {
    let onto = parse("ClassAssertion(:A :i) SubClassOf(:A :B)");
    let checker = Checker::new(&onto).unwrap();
    let mut c = candidates(&onto, &Limits::default()).remove(0);
    assert!(checker.certify(&c, u64::MAX, 9).is_ok());
    c.individuals.clear();
    let failure = checker.certify(&c, u64::MAX, 9).unwrap_err();
    assert_eq!(failure, CheckFailure::MissingIndividual);
}

// ---- bounds and determinism ----

/// A chain of alternatives and inverses that needs many contexts.
fn wide(n: usize) -> String {
    let mut out = String::from("InverseObjectProperties(:r :s)\n");
    for i in 0..n {
        let j = (i * 7 + 1) % n;
        let _ = writeln!(
            out,
            "SubClassOf(:C{i} ObjectSomeValuesFrom(:r :C{j})) \
             SubClassOf(ObjectSomeValuesFrom(:s :C{i}) ObjectUnionOf(:D{i} :C{j}))"
        );
    }
    out
}

#[test]
fn bounds_stop_the_run_with_a_reason() {
    let onto = parse(&wide(60));
    let stop = |change: &dyn Fn(&mut Limits)| {
        let mut limits = Limits::default();
        change(&mut limits);
        match run(&onto, &limits) {
            Err(Nothing::NoModel(v)) => v,
            other => panic!("{other:?}"),
        }
    };
    let gave_up = |r| vec![Attempt::GaveUp(r)];
    // Too small for the smallest batch as well.
    let every = |change: &dyn Fn(&mut Limits), r| {
        let attempts = stop(change);
        assert!(attempts.len() > 1);
        assert!(
            attempts.iter().all(|&a| a == Attempt::GaveUp(r)),
            "{attempts:?}"
        );
    };
    every(&|l| l.max_contexts = 3, GaveUp::Contexts);
    every(&|l| l.max_facts = 5, GaveUp::Facts);
    every(&|l| l.max_bytes = 1_000, GaveUp::Bytes);
    let failed = |r| vec![Attempt::Failed(r); 2];
    assert_eq!(
        stop(&|l| l.max_check_work = 100),
        failed(CheckFailure::WorkBound)
    );
    assert_eq!(
        stop(&|l| l.max_check_rounds = 0),
        failed(CheckFailure::RoundBound)
    );
    let huge = parse("SubClassOf(:A ObjectMinCardinality(4000000000 :r :B))");
    let got = run(&huge, &Limits::default());
    assert_eq!(
        got.unwrap_err(),
        Nothing::NoModel(gave_up(GaveUp::Cardinality))
    );
}

#[test]
fn equal_input_gives_equal_output() {
    let mut rng = Rng(0x5eed_0007);
    for _ in 0..60 {
        let body = random_ontology(&mut rng);
        let twice = [(); 2].map(|()| run(&parse(&body), &Limits::default()));
        assert_eq!(twice[0], twice[1], "{body}");
        let twice = [(); 2].map(|()| candidates(&parse(&body), &Limits::default()));
        assert_eq!(
            format!("{:?}", twice[0]),
            format!("{:?}", twice[1]),
            "{body}"
        );
    }
    // The roles that hold from every element to itself: here three states of automata.
    let reflexive = "ReflexiveObjectProperty(:r) InverseFunctionalObjectProperty(:r)
         SubClassOf(:C ObjectSomeValuesFrom(ObjectInverseOf(:p) ObjectMaxCardinality(1 :r :D)))
         SubClassOf(:A ObjectMinCardinality(2 :q :A)) SubClassOf(:B ObjectOneOf(:i))
         DisjointClasses(ObjectSomeValuesFrom(ObjectInverseOf(:p) ObjectAllValuesFrom(:s :E))
           ObjectUnionOf(ObjectSomeValuesFrom(:q :F) ObjectSomeValuesFrom(:r :B)) ObjectOneOf(:i :j))
         ObjectPropertyDomain(:r ObjectSomeValuesFrom(:p ObjectHasSelf(:q))) SubClassOf(:C :B)";
    let first = run(&parse(reflexive), &Limits::default());
    for _ in 0..30 {
        assert_eq!(first, run(&parse(reflexive), &Limits::default()));
    }
    let twice = [(); 2].map(|()| run(&parse(&wide(80)), &Limits::default()));
    assert_eq!(twice[0], twice[1]);
}

/// The checker must stay blind to the converted ontology, the closure and the construction,
/// and must decide every kind of axiom and expression explicitly.
#[test]
fn the_checker_is_independent_and_exhaustive() {
    let src = include_str!("checker.rs");
    for word in [
        "owl_dl_saturation",
        "InternalOntology",
        "construct::",
        "rules::",
        "C::_",
        "E::_",
    ] {
        assert!(!src.contains(word), "{word}");
    }
    // The wildcards left are over strings, in `class_name` and `role`.
    let wildcards = src.lines().filter(|l| l.trim_start().starts_with("_ =>"));
    assert_eq!(wildcards.count(), 2);
}

// ---- at-most bounds and unions ----

/// Definitions by `=2` (from `ore_ont_1066`). Every `:J` is a `:T1`, or has at most one, or at
/// least three, `:c`-successors in `:P1`. With three for `:P1` and three for `:P2` it is a
/// `:D`, and so an `:S`, whatever the union says. Neither order may depend on how `=2` is
/// written.
#[test]
fn an_at_most_bound_is_tried_before_more_successors() {
    let two = |p: &str, written: usize| {
        let (min, max) = (
            format!("ObjectMinCardinality(2 :c :{p})"),
            format!("ObjectMaxCardinality(2 :c :{p})"),
        );
        match written {
            0 => format!("ObjectExactCardinality(2 :c :{p})"),
            1 => format!("ObjectIntersectionOf({min} {max})"),
            _ => format!("ObjectIntersectionOf({max} {min})"),
        }
    };
    for written in 0..3 {
        let r = report(&format!(
            "EquivalentClasses(:J ObjectUnionOf(:N :S))
             EquivalentClasses(:T1 ObjectIntersectionOf(:J {}))
             EquivalentClasses(:T2 ObjectIntersectionOf(:J {}))
             EquivalentClasses(:D ObjectIntersectionOf(:J ObjectSomeValuesFrom(:c :P1)
               ObjectSomeValuesFrom(:c :P2)))
             SubClassOf(:D :S) SubClassOf(:X :J)",
            two("P1", written),
            two("P2", written)
        ));
        assert_eq!(r.supers("X"), Some(BTreeSet::from(["J", "X"])));
        assert_eq!(r.attempts, [Attempt::Checked; 2], "written {written}");
    }
}

/// Parts of `ore_ont_1066` in which one pair stayed open.
#[test]
fn small_parts_of_1066_leave_nothing_open() {
    for (text, class, superclass) in [
        (
            include_str!("../../tests/fixtures/shared_model/exactly-two-definitions.ofn"),
            "UBERON_2001850",
            "UBERON_0002217",
        ),
        (
            include_str!("../../tests/fixtures/shared_model/middle-of-a-union.ofn"),
            "UBERON_0003650",
            "UBERON_0003104",
        ),
    ] {
        let onto = parse_document(text);
        let r = run(&onto, &Limits::default()).unwrap();
        let index = |name: &str| {
            (0u32..)
                .zip(&r.classes)
                .find(|z| z.1.ends_with(name))
                .unwrap()
                .0
        };
        let supers = r.certificate.supers(index(class));
        assert!(!supers.unwrap().contains(&index(superclass)));
        assert!(r.open.values().all(Vec::is_empty), "{:?}", r.open);
    }
}

/// The alternatives are tried in the order of `:U1` to `:U3`. All but one of them make an `:A`
/// a `:W`. The one that does not is the first, the last, or neither.
#[test]
fn an_alternative_in_the_middle_of_a_union_is_tried() {
    let passes = [("U2", "U3"), ("U1", "U2"), ("U1", "U3")].map(|(u, v)| {
        let r = report(&format!(
            "EquivalentClasses(:A ObjectUnionOf(:B :C :D)) SubClassOf(:X :A)
             SubClassOf(:B :U1) SubClassOf(:C :U2) SubClassOf(:D :U3)
             SubClassOf(:{u} :W) SubClassOf(:{v} :W)"
        ));
        assert_eq!(r.supers("X"), Some(BTreeSet::from(["A", "X"])));
        r.attempts.len()
    });
    assert_eq!(passes, [2, 2, 3], "and not one pass more than that takes");
}

/// `n` classes `:Xi` that are a `:W` by every one of `members` alternatives, so that no pass
/// can refute it.
fn never_refuted(n: usize, members: usize) -> String {
    let below = |i: usize| format!("SubClassOf(ObjectSomeValuesFrom(:r :B{i}) :W)\n");
    let member = |i: usize| format!(" :B{i}");
    let union = (0..members).map(member).collect::<String>();
    let class =
        |i: usize| format!("SubClassOf(:X{i} ObjectSomeValuesFrom(:r ObjectUnionOf({union})))\n");
    (0..members).map(below).collect::<String>() + &(0..n).map(class).collect::<String>()
}

/// Two orders, and one pass for each alternative between, but not more than four.
#[test]
fn passes_for_the_middle_alternatives_are_bounded_by_number() {
    for (members, passes) in [(2, 2), (3, 3), (5, 5), (6, 6), (7, 6), (12, 6)] {
        let r = report(&never_refuted(1, members));
        assert_eq!(r.supers("X0"), Some(BTreeSet::from(["W", "X0"])));
        assert!(r.open.values().any(|open| !open.is_empty()), "not known");
        assert_eq!(r.attempts.len(), passes, "{members} members");
    }
}

/// They are for at most 1,000 undecided classes.
#[test]
fn passes_for_the_middle_alternatives_are_for_few_classes() {
    assert_eq!(report(&never_refuted(1_000, 4)).attempts.len(), 4);
    assert_eq!(report(&never_refuted(1_001, 4)).attempts.len(), 2);
}

/// The third alternative refutes the pair, though the second brings nothing.
#[test]
fn a_pass_that_brings_nothing_does_not_end_the_passes() {
    for refuting in 0..5 {
        let below = |i: usize| {
            let above = if i == refuting {
                String::new()
            } else {
                format!("SubClassOf(:U{i} :W)")
            };
            format!("SubClassOf(:B{i} :U{i}) {above}\n")
        };
        let r = report(&format!(
            "EquivalentClasses(:A ObjectUnionOf(:B0 :B1 :B2 :B3 :B4)) SubClassOf(:X :A)\n{}",
            (0..5).map(below).collect::<String>()
        ));
        assert_eq!(
            r.supers("X"),
            Some(BTreeSet::from(["A", "X"])),
            "{refuting}"
        );
    }
}

/// `:A` is empty, which shows only once a choice is made. In batches it gets each of the two
/// orders, and without a look at bounds each of them again if there is a bound at all.
#[test]
fn batches_try_both_orders_without_a_look_at_bounds() {
    let body = "SubClassOf(:A ObjectUnionOf(:B :D)) DisjointClasses(:X :Y)
         SubClassOf(:B ObjectSomeValuesFrom(:r ObjectIntersectionOf(:X :Y1)))
         SubClassOf(:D ObjectSomeValuesFrom(:r ObjectIntersectionOf(:X :Y2)))
         SubClassOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:Y1)))
         SubClassOf(:A ObjectAllValuesFrom(:r ObjectComplementOf(:Y2)))";
    let limits = Limits {
        batch: 100,
        ..Limits::default()
    };
    let attempts = |body: &str| {
        let r = run(&parse(body), &limits).unwrap();
        assert!(!r.certifies("A") && r.certifies("B"));
        r.attempts.len()
    };
    let bound = "SubClassOf(:Q ObjectMaxCardinality(2 :c :P))";
    assert_eq!(attempts(&format!("{body} {bound}")), 2 * attempts(body));
}

/// The same as [`a_run_is_not_worse_than_without_a_look_at_bounds`], for what is certified in
/// batches.
#[test]
fn batches_are_not_worse_than_without_a_look_at_bounds() {
    let mut rng = Rng(0x5eed_0009);
    let limits = Limits {
        batch: 3,
        ..Limits::default()
    };
    let mut certified = 0;
    for _ in 0..3_000 {
        let body = random_ontology(&mut rng);
        let onto = parse(&body);
        let internal = convert_ontology(&onto).unwrap();
        let closure = saturate(&internal);
        let go = |change: fn(&mut Rules)| {
            let checker = Checker::new(&onto).ok()?;
            let made = run_with(checker, &internal, &closure, &limits, change);
            made.ok().map(|r| r.certificate)
        };
        let Some(without) = go(|rules| rules.bounds.clear()) else {
            continue;
        };
        let with = go(|_| {}).unwrap_or_else(|| panic!("no certificate\n{body}"));
        certified += 1;
        for i in 0..6 {
            assert!(
                without.supers(i).is_none() || with.supers(i).is_some(),
                "{i}\n{body}"
            );
        }
    }
    assert!(certified > 1_000);
}

/// `:T` asks for `requests` times `n` successors where `n` are allowed.
fn crowded(requests: usize, n: usize) -> String {
    let ask = |k: usize| format!("SubClassOf(:T ObjectMinCardinality({n} :c :P{k}))\n");
    (0..requests).map(ask).collect::<String>()
        + &format!("SubClassOf(:T ObjectMaxCardinality({n} :c owl:Thing))")
}

/// Beyond a size nothing is shared. That costs the certificate of `:T` and no other.
#[test]
fn successors_are_not_shared_beyond_a_size() {
    assert!(report(&crowded(10, 30)).certifies("T"));
    let r = report(&crowded(20, 300));
    assert!(!r.certifies("T"));
    assert_eq!(r.certificate.certified(), 20);
}

/// The steps to share successors count: the deadline is seen between them.
#[test]
fn sharing_successors_is_counted_work() {
    let others = (0..600).map(|i| format!("SubClassOf(:A{i} :B{i})\n"));
    let onto = parse(&(others.collect::<String>() + &crowded(3, 900)));
    let internal = convert_ontology(&onto).unwrap();
    let closure = saturate(&internal);
    let checker = Checker::new(&onto).unwrap();
    let roles = internal.vocabulary.roles().map(|(_, iri)| iri);
    let rules = Rules::new(&internal, &closure, checker.automata(roles), false).unwrap();
    let classes: Vec<u32> = (0..internal.vocabulary.num_classes() as u32).collect();
    let (limits, mut cost) = (Limits::default(), Cost::default());
    let made = Constructor::new(&internal, &rules, &classes, &[], &limits, &mut cost).unwrap();
    let t = checker
        .classes()
        .iter()
        .position(|c| c == "urn:t#T")
        .unwrap();
    let t = internal
        .vocabulary
        .classes()
        .find(|c| c.1 == checker.classes()[t])
        .unwrap();
    let past = Limits {
        deadline: Some(std::time::Instant::now()),
        ..Limits::default()
    };
    assert_eq!(made.serve(t.0.index(), &limits), Ok(()));
    assert_eq!(made.serve(t.0.index(), &past), Err(GaveUp::Deadline));
}

/// An alternative that breaks an at-most bound, or is one that is broken already, is passed
/// over at once, not after a failed round.
#[test]
fn an_alternative_that_breaks_a_bound_is_passed_over() {
    for body in [
        "SubClassOf(:X ObjectMinCardinality(2 :c :P))
         SubClassOf(:X ObjectUnionOf(:Y ObjectMaxCardinality(1 :c :P)))",
        "SubClassOf(:X ObjectMaxCardinality(2 :c :P))
         SubClassOf(:X ObjectUnionOf(:Y ObjectMinCardinality(3 :c :P)))",
    ] {
        let onto = parse(body);
        let r = run(&onto, &Limits::default()).unwrap();
        assert_eq!(r.supers("X"), Some(BTreeSet::from(["X", "Y"])));
        for c in candidates(&onto, &Limits::default()) {
            let x = c.classes.iter().position(|c| c == "urn:t#X").unwrap();
            let y = c.classes.iter().position(|c| c == "urn:t#Y").unwrap();
            assert!(c.labels[x].contains(&(y as u32)), "{body}");
        }
    }
}

/// Four successors are asked for, two are allowed: they are shared.
#[test]
fn successors_are_shared_under_an_at_most_bound() {
    let r = report(
        "SubClassOf(:X ObjectExactCardinality(2 :c :P)) SubClassOf(:Q :P) SubClassOf(:R :P)
         SubClassOf(:X ObjectMinCardinality(2 :c :Q)) SubClassOf(:X ObjectMinCardinality(2 :c :R))",
    );
    assert!(r.certifies("X"));
}

/// `:Q1` is one of the two `:Q` that `:X` needs, so the other must share with `:R`, not with
/// `:Q1` (`UBERON_0010867` in `ore_ont_1066`).
#[test]
fn a_request_does_not_share_with_a_more_specific_one() {
    let r = report(
        "SubClassOf(:X ObjectExactCardinality(2 :c :P)) SubClassOf(:Q :P) SubClassOf(:R :P)
         SubClassOf(:Q1 :Q) SubClassOf(:X ObjectMinCardinality(2 :c :Q))
         SubClassOf(:X ObjectSomeValuesFrom(:c :Q1)) SubClassOf(:X ObjectSomeValuesFrom(:c :R))",
    );
    assert!(r.certifies("X"));
}

/// A builder that ignores the bound gives `:X` four successors where two are allowed. The
/// checker must not certify `:X` by that candidate, whatever the builder meant.
#[test]
fn a_wrong_choice_of_successors_is_rejected_by_the_checker() {
    let onto = parse(
        "SubClassOf(:X ObjectExactCardinality(2 :c :P)) SubClassOf(:Q :P) SubClassOf(:R :P)
         SubClassOf(:X ObjectMinCardinality(2 :c :Q)) SubClassOf(:X ObjectMinCardinality(2 :c :R))",
    );
    let checker = Checker::new(&onto).unwrap();
    let certifies_x = |bounds| {
        let way = Way {
            bounds,
            ..Way::default()
        };
        let made = candidates_of(&onto, &Limits::default(), &[way]);
        assert!(!made.is_empty());
        let x = checker.class("urn:t#X").unwrap();
        made.iter().any(|c| {
            let certificate = checker.certify(c, u64::MAX, 9).unwrap();
            assert!(certificate.certified() > 0, "the rest is a model");
            certificate.supers(x).is_some()
        })
    };
    assert!(!certifies_x(false));
    assert!(certifies_x(true));
}

/// Looking at bounds can make a choice worse. What a run certifies with neither that nor the
/// passes for the middle alternatives, it certifies with them too.
#[test]
fn a_run_is_not_worse_than_without_a_look_at_bounds() {
    let mut rng = Rng(0x5eed_0008);
    let (mut certified, mut better) = (0, 0);
    for _ in 0..3_000 {
        let body = random_ontology(&mut rng);
        let onto = parse(&body);
        let internal = convert_ontology(&onto).unwrap();
        let closure = saturate(&internal);
        let go = |change: fn(&mut Rules)| {
            let checker = Checker::new(&onto).ok()?;
            let made = run_with(checker, &internal, &closure, &Limits::default(), change);
            made.ok().map(|r| r.certificate)
        };
        let with = go(|_| {});
        let without = go(|rules| {
            rules.bounds.clear();
            rules.widest = 0;
        });
        let Some(without) = without else {
            better += usize::from(with.is_some());
            continue;
        };
        let with = with.unwrap_or_else(|| panic!("no certificate\n{body}"));
        certified += 1;
        better += usize::from(with != without);
        for i in 0..6 {
            match (without.supers(i), with.supers(i)) {
                (Some(a), Some(b)) => assert!(b.iter().all(|d| a.contains(d)), "{i}\n{body}"),
                (a, _) => assert!(a.is_none(), "{i}\n{body}"),
            }
        }
    }
    println!("{certified} certified, {better} better");
    assert!(certified > 1_000 && better > 0);
}
