//! The search against the direct one and against enumeration.
#![allow(clippy::unwrap_used, clippy::many_single_char_names)]

use super::{
    direct_tests::{AXIOMS, FORMS, Rng},
    plan::plan,
    search::{Stop, run},
    search_direct,
    tests::{args, document, key, parse},
    *,
};

fn later() -> Instant {
    Instant::now() + Duration::from_secs(60)
}
/// One size, starting with a single conflict to go through all rounds.
fn find(onto: &Ontology, query: &[String], n: usize) -> Option<Model> {
    let plan = plan(onto, query, later()).ok().unwrap();
    let mut model = run(&plan, n..=n, 1, later()).ok().unwrap()?;
    model.complete(&screen(onto));
    Some(model)
}
/// Is there a model of size `n`? The searches must agree, and the model must
/// pass the check.
fn agree(body: &str, query: &[&str], n: usize) -> bool {
    let (onto, query) = (
        parse(body),
        query.iter().map(|x| key(x)).collect::<Vec<_>>(),
    );
    let found = find(&onto, &query, n);
    if let Some(m) = &found {
        assert_eq!(m.check(&onto, &query), Ok(()), "{body} {query:?} {m:?}");
        assert_eq!(m.size, n);
    }
    let direct = search_direct::find(&onto, &query, n, later()).ok().unwrap();
    assert_eq!(
        found.is_some(),
        direct.is_some(),
        "{body} {query:?} size {n}"
    );
    found.is_some()
}
/// Few names, so that the axioms interact.
fn shrink(body: &str, names: &[(&str, &str)]) -> String {
    names
        .iter()
        .fold(body.into(), |b, (from, to)| b.replace(from, to))
}
const TWO: [(&str, &str); 11] = [
    (":copy", ":q"),
    (":comp", ":q"),
    (":inv", ":p"),
    (":sym", ":p"),
    (":none", ":q"),
    (":missing", ":p"),
    (":Empty", ":B"),
    (":Missing", ":A"),
    (":C", ":A"),
    (":c", ":a"),
    (":d", ":b"),
];
const ONE: [(&str, &str); 2] = [(":q", ":p"), (":b", ":a")];

fn random(rng: &mut Rng, n: usize) -> (String, Vec<&'static str>) {
    let mut used = vec![];
    let mut body = vec![];
    for _ in 0..=rng.below(6) {
        let name = AXIOMS[rng.below(AXIOMS.len())];
        if name == "LongChain" {
            continue;
        }
        used.push(name);
        body.push(rng.axiom(name, n));
    }
    // Without individuals most axioms hold in an empty interpretation.
    let form = rng.below(FORMS.len());
    used.push(FORMS[form]);
    let (x, a) = (rng.expr(form, 2, n), rng.person());
    body.push(format!("ClassAssertion({x} {a})"));
    (body.join(" "), used)
}
const QUERIES: [&[&str]; 4] = [&[], &["A"], &["B"], &["A", "B"]];

#[test]
fn agrees_with_direct_search() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    let mut tally: BTreeMap<String, [usize; 2]> = BTreeMap::new();
    for round in 0..2500 {
        let n = [1, 2, 3, 3, 4, 5][round % 6];
        let (body, used) = random(&mut rng, n);
        let small = shrink(&body, &TWO);
        for body in [body, small] {
            let query = QUERIES[rng.below(4)];
            let found = usize::from(!agree(&body, query, n));
            let inverse = body.contains("ObjectInverseOf").then_some("inverse");
            let query = format!("query {}", query.len());
            for name in used.iter().copied().chain(inverse).chain([query.as_str()]) {
                tally.entry(name.into()).or_default()[found] += 1;
            }
        }
    }
    // Run with --nocapture to see the counts.
    println!("{tally:?}");
    // All kinds but the long chain, plus inverse and the queries.
    assert_eq!(tally.len(), AXIOMS.len() - 1 + FORMS.len() + 1 + 3);
    for (name, [yes, no]) in tally {
        assert!(yes >= 50 && no >= 50, "{name} {yes} {no}");
    }
}

/// Try every interpretation of the names in use.
fn enumerate(onto: &Ontology, query: &[String], n: usize) -> bool {
    let screen = screen(onto);
    let bits = screen.classes.len() * n + screen.properties.len() * n * n;
    let places = n.pow(u32::try_from(screen.individuals.len()).unwrap());
    assert!(bits <= 12, "{bits}");
    (0..places).any(|place| {
        let individuals: BTreeMap<_, _> = (screen.individuals.iter())
            .scan(place, |at, x| {
                let i = *at % n;
                *at /= n;
                Some((x.to_string(), i))
            })
            .collect();
        let mut m = Model {
            size: n,
            individuals,
            ..Model::default()
        };
        (0..1_u32 << bits).any(|set| {
            let mut bits = (0..bits).map(|k| set >> k & 1 == 1);
            let mut take = || bits.next().unwrap();
            for x in &screen.classes {
                let members = (0..n).filter(|_| take()).collect();
                m.classes.insert(x.to_string(), members);
            }
            for x in &screen.properties {
                let pairs = (0..n * n).filter(|_| take()).map(|k| (k / n, k % n));
                m.properties.insert(x.to_string(), pairs.collect());
            }
            m.check(onto, query).is_ok()
        })
    })
}
#[test]
fn agrees_with_enumeration() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let mut tally = [[0; 2]; 4];
    let mut kinds: BTreeMap<_, [usize; 2]> = BTreeMap::new();
    for round in 0..500 {
        let n = [1, 2, 2, 2, 3][round % 5];
        let (body, used) = random(&mut rng, n);
        let mut body = shrink(&body, &TWO);
        if n == 3 {
            body = shrink(&body, &ONE);
        }
        let onto = parse(&body);
        let names = screen(&onto);
        if names.classes.len() * n + names.properties.len() * n * n > 12 {
            continue;
        }
        let query: Vec<_> = (QUERIES[rng.below(4)].iter())
            .map(|x| key(x))
            .filter(|x| names.classes.contains(x.as_str()))
            .collect();
        let found = find(&onto, &query, n).is_some();
        let expected = enumerate(&onto, &query, n);
        assert_eq!(found, expected, "{body} {query:?} size {n}");
        tally[n][usize::from(!found)] += 1;
        for name in used {
            kinds.entry(name).or_default()[usize::from(!found)] += 1;
        }
    }
    println!("{tally:?} {kinds:?}");
    assert!(tally[1..].iter().flatten().all(|&n| n >= 20), "{tally:?}");
    assert_eq!(kinds.len(), AXIOMS.len() - 1 + FORMS.len());
    assert!(kinds.values().flatten().all(|&n| n >= 5), "{kinds:?}");
}

/// Counting to 0, 1, the size and one more, against arithmetic.
#[test]
fn cardinalities() {
    for n in 1..=5 {
        for k in [0, 1, n - 1, n, n + 1] {
            // All elements are successors.
            let all =
                |form| format!("ClassAssertion({form}({k} owl:topObjectProperty owl:Thing) :a)");
            assert_eq!(agree(&all("ObjectMinCardinality"), &[], n), k <= n);
            assert_eq!(agree(&all("ObjectMaxCardinality"), &[], n), n <= k);
            assert_eq!(agree(&all("ObjectExactCardinality"), &[], n), n == k);
            for r in [":p", "ObjectInverseOf(:p)"] {
                for (form, yes, no) in [
                    ("ObjectMinCardinality", k <= n, k > 0),
                    ("ObjectMaxCardinality", true, k < n),
                    ("ObjectExactCardinality", k <= n, true),
                ] {
                    let x = format!("{form}({k} {r} :A)");
                    let what = format!("{x} size {n}");
                    assert_eq!(
                        agree(&format!("ClassAssertion({x} :a)"), &[], n),
                        yes,
                        "{what}"
                    );
                    let not = format!("ClassAssertion(ObjectComplementOf({x}) :a)");
                    assert_eq!(agree(&not, &[], n), no, "not {what}");
                    // Exactly m successors in :A, which are never :a.
                    for m in 0..n {
                        let holds = match form {
                            "ObjectMinCardinality" => m >= k,
                            "ObjectMaxCardinality" => m <= k,
                            _ => m == k,
                        };
                        let body = format!(
                            "ClassAssertion({x} :a) ClassAssertion(ObjectMinCardinality({m} {r} :A) :a) ClassAssertion(ObjectMaxCardinality({m} {r} :A) :a) ClassAssertion(ObjectAllValuesFrom({r} ObjectComplementOf(ObjectOneOf(:a))) :a)"
                        );
                        assert_eq!(agree(&body, &[], n), holds, "{what} {m}");
                    }
                }
            }
        }
    }
}

/// Numbering the elements by individual must leave room for every way in which
/// the query element, the individuals and the other elements can coincide.
#[test]
fn individuals_and_query_share_elements_freely() {
    let names = [":a", ":b", ":c"];
    for query in [&[][..], &["A"]] {
        // The query element is the individual `at`, or none of them.
        for at in 0..=3 {
            let class = match names.get(at) {
                Some(a) => format!("EquivalentClasses(:A ObjectOneOf({a}))"),
                None => "SubClassOf(:A ObjectComplementOf(ObjectOneOf(:a :b :c)))".into(),
            };
            // Bit i joins or parts pair i.
            for joined in 0..8_u32 {
                let mut body = vec![class.clone()];
                let mut groups = [0, 1, 2];
                for (i, (x, y)) in [(0, 1), (0, 2), (1, 2)].into_iter().enumerate() {
                    let same = joined >> i & 1 == 1;
                    let kind = if same { "Same" } else { "Different" };
                    let kind = kind.to_owned() + if same { "Individual" } else { "Individuals" };
                    body.push(format!("{kind}({} {})", names[x], names[y]));
                    if same {
                        let (from, to) = (groups[y], groups[x]);
                        groups
                            .iter_mut()
                            .filter(|g| **g == from)
                            .for_each(|g| *g = to);
                    }
                }
                let body = body.join(" ");
                let distinct = BTreeSet::from(groups).len();
                // Two joined pairs join the third.
                let consistent = joined.count_ones() != 2;
                let needed = distinct + usize::from(at == 3 && !query.is_empty());
                for n in 1..=5 {
                    let expected = consistent && n >= needed;
                    assert_eq!(
                        agree(&body, query, n),
                        expected,
                        "{body} {query:?} size {n}"
                    );
                }
            }
        }
    }
    // More individuals than elements, so some are not numbered.
    let many = |i| format!("ClassAssertion(:B{i} :a{i})");
    let many = (0..9).map(many).collect::<Vec<_>>().join(" ");
    let apart = "DisjointClasses(:B0 :B8) DisjointClasses(:B1 :B8) DisjointClasses(:B0 :B1)";
    for n in 1..=4 {
        assert_eq!(agree(&format!("{many} {apart}"), &["B8"], n), n >= 3);
    }
}

#[test]
fn an_open_size_is_not_refuted() {
    // Nine disjoint successors.
    let some = |i| format!("SubClassOf(:A ObjectSomeValuesFrom(:p :B{i}))");
    let mut body: Vec<_> = (0..9).map(some).collect();
    let list: Vec<_> = (0..9).map(|i| format!(":B{i}")).collect();
    body.push(format!("DisjointClasses({})", list.join(" ")));
    let body = body.join(" ");
    let (onto, query) = (parse(&body), [key("A")]);
    let plan = plan(&onto, &query, later()).ok().unwrap();
    // Size 7 is not settled in time, and the caller must hear of it.
    let soon = Instant::now() + Duration::from_millis(1);
    assert!(matches!(run(&plan, 7..=8, 1, soon), Err(Stop::Limit)));
    for conflicts in [1, 1000] {
        assert!(matches!(run(&plan, 1..=6, conflicts, later()), Ok(None)));
        let found = run(&plan, 1..=9, conflicts, later()).ok().unwrap();
        assert_eq!(found.unwrap().size, 9);
    }
}

#[test]
fn plan_leaves_out_what_the_query_cannot_reach() {
    let body = "SubClassOf(:A :B) SubClassOf(:B ObjectSomeValuesFrom(:p :C)) ObjectPropertyRange(:p :D) DisjointClasses(:C :D :E) SubClassOf(:F ObjectSomeValuesFrom(:q :A)) TransitiveObjectProperty(:q) SubClassOf(ObjectSomeValuesFrom(:q :B) :A) Declaration(NamedIndividual(:a))";
    let onto = parse(body);
    let rules = |x| plan(&onto, &[key(x)], later()).ok().unwrap().rules.len();
    assert_eq!([rules("A"), rules("C"), rules("F")], [4, 0, 7]);
    for (class, expected) in [("A", false), ("C", true), ("D", true), ("F", false)] {
        assert_eq!(agree(body, &[class], 3), expected, "{class}");
    }
    // Names left out are listed in the answer all the same.
    let onto = document(body);
    let found = diagnose(&args(&["urn:t:D"], 1), onto.as_bytes(), None).unwrap();
    let Outcome::Checked { model: Some(m), .. } = found else {
        panic!("{found:?}")
    };
    assert_eq!((m.classes.len(), m.properties.len()), (6, 2));
    assert_eq!(m.individuals[&key("a")], 0);
}

/// The work must not multiply with each level of nesting.
#[test]
fn nested_restrictions_stay_small() {
    let mut x = String::from(":A");
    for i in 0..60 {
        let form = ["ObjectAllValuesFrom", "ObjectSomeValuesFrom"][i % 2];
        x = format!("{form}(:p {x})");
    }
    let onto = document(&format!("SubClassOf(:A {x}) SubClassOf({x} :B)"));
    let mut args = args(&["urn:t:A"], 16);
    args.timeout_ms = Some(60_000);
    let found = diagnose(&args, onto.as_bytes(), None).unwrap();
    assert!(matches!(found, Outcome::Checked { .. }), "{found:?}");
}
