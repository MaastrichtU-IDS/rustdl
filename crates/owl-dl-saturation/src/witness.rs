//! Optional bounded inverse-role inferences. Work against a frozen EL closure.
//! For each x in X choose one y for X <= exists r.M and then one z for
//! M <= exists s.Y. Only the path identifies occurrences. Neither equality
//! nor inequality follows from comparing their class ids. In particular,
//! never insert y's extra labels into M's row, even temporarily.
// Follow the role-chain notation r(x,y), s(y,z) throughout.
#![allow(clippy::many_single_char_names)]
use super::{
    ClassId, ExistentialFact, InternalOntology, Role, RoleId, WorklistEngine,
    build_signed_role_hierarchy, has_polarity_axioms,
};
use hashbrown::HashMap;
use std::time::Instant;

type Edge = (RoleId, ClassId);
#[derive(Default)]
struct Delta {
    labels: Vec<ClassId>,
    edges: Vec<Edge>,
    clash: bool,
}

#[derive(Default)]
struct LeafCache {
    rows: HashMap<(ClassId, Vec<ClassId>), Delta>,
    words: usize,
    hits: usize,
}

struct Paths<'a> {
    e: &'a WorklistEngine,
    reverse: Vec<Vec<RoleId>>,
    can_join: Vec<Option<bool>>,
    heads: HashMap<Edge, Vec<ClassId>>,
    back: HashMap<(ClassId, RoleId), Vec<ClassId>>,
    joins: HashMap<(RoleId, RoleId), Vec<RoleId>>,
    chains: HashMap<(RoleId, RoleId), Vec<RoleId>>,
}

impl Paths<'_> {
    fn compose(&mut self, r: RoleId, s: RoleId) -> &[RoleId] {
        let e = self.e;
        self.chains.entry((r, s)).or_insert_with(|| {
            e.rules
                .chain_axioms
                .iter()
                .filter_map(|&(a, b, c)| (e.is_sub_role(r, a) && e.is_sub_role(s, b)).then_some(c))
                .collect()
        })
    }

    fn fire(&mut self, r: RoleId, x: ClassId, out: &mut Vec<ClassId>) {
        let e = self.e;
        out.extend(
            self.heads
                .entry((r, x))
                .or_insert_with(|| {
                    let mut h = Vec::new();
                    for b in e.supers_of_class(x) {
                        for &i in &e.existential_triggers_by_body[b.index() as usize] {
                            let t = &e.rules.existential_triggers[i];
                            if e.is_sub_role(r, t.role) {
                                h.push(t.head);
                            }
                        }
                    }
                    h
                })
                .iter()
                .copied(),
        );
    }

    // Given r(x,y), infer labels of this y only. For each q(x,w) we can
    // use y -> x -> w, or reverse the result of w -> x -> y. The latter
    // does not require the ontology to declare a separate mirrored chain.
    fn context(&mut self, x: ClassId, r: RoleId, out: &mut Vec<ClassId>) {
        if let Some(h) = self.back.get(&(x, r)) {
            out.extend(h);
            return;
        }
        let e = self.e;
        let mut h = Vec::new();
        for j in 0..self.reverse[r.index() as usize].len() {
            self.fire(self.reverse[r.index() as usize][j], x, &mut h);
        }
        // The chain join depends only on the two roles. Compute it once
        // across all roots, including the common empty result.
        // Reject both chain orientations before walking a high-degree
        // root. A direct inverse trigger above still applies independently.
        let ri = r.index() as usize;
        if *self.can_join[ri].get_or_insert_with(|| {
            e.rules.chain_axioms.iter().any(|&(a, b, c)| {
                self.reverse[ri].contains(&a)
                    || (e.is_sub_role(r, b) && !self.reverse[c.index() as usize].is_empty())
            })
        }) {
            for &idx in &e.facts_by_sub[x.index() as usize] {
                let f = e.facts[idx];
                let roles = self.joins.entry((r, f.role)).or_insert_with(|| {
                    let mut v = Vec::new();
                    for &(a, b, c) in &e.rules.chain_axioms {
                        if e.is_sub_role(f.role, b) && self.reverse[r.index() as usize].contains(&a)
                        {
                            v.push(c);
                        }
                        if e.is_sub_role(r, b) && self.reverse[f.role.index() as usize].contains(&a)
                        {
                            v.extend(&self.reverse[c.index() as usize]);
                        }
                    }
                    v
                });
                for j in 0..roles.len() {
                    self.fire(self.joins[&(r, f.role)][j], f.target, &mut h);
                }
            }
        }
        h.sort_unstable_by_key(|c| c.index());
        h.dedup();
        out.extend(&h);
        self.back.insert((x, r), h);
    }

    // Close only labels additional to the filler. Existential edges of
    // these labels hold at the chosen occurrence and can be rolled up.
    fn close(&mut self, y: ClassId, d: &mut Delta) {
        let e = self.e;
        for i in 0..d.edges.len() {
            let (r, z) = d.edges[i];
            self.fire(r, z, &mut d.labels);
        }
        d.labels.retain(|&b| !e.subsumers.contains(y, b));
        let mut i = 0;
        while i < d.labels.len() {
            let b = d.labels[i];
            if d.labels[..i].contains(&b) {
                d.labels.swap_remove(i);
                continue;
            }
            let k = b.index() as usize;
            let has = |c: &ClassId| e.subsumers.contains(y, *c) || d.labels.contains(c);
            if e.is_unsat_class(b)
                || e.disjoints_by_class[k].iter().any(has)
                || e.conjunctive_unsat_by_body[k]
                    .iter()
                    .any(|&j| e.rules.conjunctive_unsat[j].bodies.iter().all(has))
            {
                d.clash = true;
                return;
            }
            for &j in &e.conjunctive_by_body[k] {
                let t = &e.rules.conjunctive_triggers[j];
                if !e.subsumers.contains(y, t.head)
                    && !d.labels.contains(&t.head)
                    && t.bodies
                        .iter()
                        .all(|&a| e.subsumers.contains(y, a) || d.labels.contains(&a))
                {
                    d.labels.push(t.head);
                }
            }
            if e.subsumers.subsumers_count(b) > 1 {
                for a in e.supers_of_class(b) {
                    if !e.subsumers.contains(y, a) && !d.labels.contains(&a) {
                        d.labels.push(a);
                    }
                }
            }
            for &j in &e.facts_by_sub[k] {
                let f = e.facts[j];
                if !e.seen_facts.contains(&(y, f.role, f.target)) {
                    d.edges.push((f.role, f.target));
                }
            }
            i += 1;
        }
    }

    fn roll(&mut self, x: ClassId, r: RoleId, d: &Delta, parent: &mut Delta) {
        let e = self.e;
        if d.clash {
            parent.clash = true;
            return;
        }
        for b in &d.labels {
            for &i in &e.existential_triggers_by_body[b.index() as usize] {
                let t = &e.rules.existential_triggers[i];
                if e.is_sub_role(r, t.role) && !e.subsumers.contains(x, t.head) {
                    parent.labels.push(t.head);
                }
            }
        }
        for &(s, y) in &d.edges {
            for &p in self.compose(r, s) {
                if !e.seen_facts.contains(&(x, p, y)) {
                    parent.edges.push((p, y));
                }
            }
        }
    }

    // A leaf starts with no extra outgoing edges. Its local closure
    // depends only on its filler and the full incoming label sequence.
    // The parent and its edge are deliberately applied *after* lookup.
    fn leaf(
        &mut self,
        cache: &mut LeafCache,
        y: ClassId,
        d: &mut Delta,
        x: ClassId,
        r: RoleId,
        parent: &mut Delta,
    ) {
        if d.labels.is_empty() {
            return;
        }
        let key = (y, std::mem::take(&mut d.labels));
        if let Some(closed) = cache.rows.get(&key) {
            cache.hits += 1;
            self.roll(x, r, closed, parent);
            return;
        }
        d.labels.clone_from(&key.1);
        self.close(y, d);
        self.roll(x, r, d, parent);
        // Cap retained vectors as well as the number of entries.
        let cost = key.1.capacity() + d.labels.capacity() + 2 * d.edges.capacity();
        if cache.rows.len() < 65536 && cache.words + cost <= 2_000_000 {
            cache.words += cost;
            cache.rows.insert(key, std::mem::take(d));
        }
    }

    fn scan(
        &mut self,
        changed: Option<&[bool]>,
        deadline: Option<Instant>,
    ) -> Option<Vec<(ClassId, Delta)>> {
        let e = self.e;
        let mut out = Vec::new();
        let mut steps = 0usize;
        let mut cache = LeafCache::default();
        // The inverse leg depends only on the edge role in this frozen
        // closure. Keep the seen-fact test specific to the current root.
        let mut loops = vec![None; self.reverse.len()];
        for (k, indices) in e.facts_by_sub.iter().enumerate() {
            let x = ClassId::new(u32::try_from(k).expect("id fits u32"));
            if indices.is_empty() || e.is_unsat_class(x) {
                continue;
            }
            let mut root = Delta::default();
            for &i in indices {
                steps += 1;
                if steps.is_multiple_of(1024) && deadline.is_some_and(|t| Instant::now() >= t) {
                    return None;
                }
                let f = e.facts[i];
                if changed.is_some_and(|row| !row[k] && !row[f.target.index() as usize]) {
                    continue;
                }
                let role = f.role.index() as usize;
                let heads = loops[role].get_or_insert_with(|| {
                    e.rules
                        .chain_axioms
                        .iter()
                        .filter_map(|&(a, b, c)| {
                            (e.is_sub_role(f.role, a) && self.reverse[role].contains(&b))
                                .then_some(c)
                        })
                        .collect::<Vec<_>>()
                });
                for &c in heads.iter() {
                    if !e.seen_facts.contains(&(x, c, x)) {
                        root.edges.push((c, x));
                    }
                }
                let mut d = Delta::default();
                self.context(x, f.role, &mut d.labels);
                self.leaf(&mut cache, f.target, &mut d, x, f.role, &mut root);
                if root.clash {
                    break;
                }
            }
            if root.clash || !root.edges.is_empty() || !root.labels.is_empty() {
                out.push((x, root));
            }
        }
        // Include inherited first legs at existential trigger bodies. The second
        // leg can be an arbitrary materialised path, including transitivity.
        for f in &e.rules.existential_facts {
            let (r, m) = (f.role, f.target);
            for id in e.subsumed_by.row_ascending(f.sub.index() as usize) {
                let x = ClassId::new(id);
                if x != f.sub && e.existential_triggers_by_body[id as usize].is_empty() {
                    continue;
                }
                if e.is_unsat_class(x) {
                    continue;
                }
                let mut root = Delta::default();
                for &i in &e.facts_by_sub[m.index() as usize] {
                    steps += 1;
                    if steps.is_multiple_of(1024) && deadline.is_some_and(|t| Instant::now() >= t) {
                        return None;
                    }
                    let g = e.facts[i];
                    if changed.is_some_and(|row| {
                        !row[id as usize]
                            && !row[m.index() as usize]
                            && !row[g.target.index() as usize]
                    }) {
                        continue;
                    }
                    let mut leaf = Delta::default();
                    for j in 0..self.compose(r, g.role).len() {
                        let t = self.compose(r, g.role)[j];
                        self.context(x, t, &mut leaf.labels);
                    }
                    if leaf.labels.is_empty() {
                        continue;
                    }
                    self.context(m, g.role, &mut leaf.labels);
                    let mut mid = Delta::default();
                    self.leaf(&mut cache, g.target, &mut leaf, m, g.role, &mut mid);
                    if mid.clash {
                        root.clash = true;
                        break;
                    }
                    if mid.labels.is_empty() && mid.edges.is_empty() {
                        continue;
                    }
                    self.context(x, r, &mut mid.labels);
                    self.close(m, &mut mid);
                    self.roll(x, r, &mid, &mut root);
                }
                if root.clash || !root.edges.is_empty() || !root.labels.is_empty() {
                    out.push((x, root));
                }
            }
        }
        if std::env::var_os("RUSTDL_TIMING").is_some() {
            eprintln!(
                "WITNESS paths={steps} cached={} cache_hits={} joins={}",
                cache.rows.len(),
                cache.hits,
                self.joins.len()
            );
        }
        Some(out)
    }
}

pub(super) fn extend(
    o: &InternalOntology,
    e: &mut WorklistEngine,
    deadline: Option<Instant>,
) -> bool {
    if std::env::var("RUSTDL_SAT_WITNESS").as_deref() != Ok("1") || !has_polarity_axioms(o) {
        return false;
    }
    if std::env::var("RUSTDL_POSITIVE").as_deref() == Ok("1") {
        refine(o, e, deadline)
    } else {
        apply(o, e, deadline)
    }
}

// A first roll-up can change a type used by another witness. Revisit
// paths touching a changed endpoint or intermediate class. This is a
// bounded selection heuristic, not a completeness or fixed-point test.
fn refine(o: &InternalOntology, e: &mut WorklistEngine, deadline: Option<Instant>) -> bool {
    let counts = |e: &WorklistEngine, k: usize| {
        let c = ClassId::new(u32::try_from(k).expect("id fits u32"));
        (
            e.facts_by_sub[k].len(),
            e.subsumers.subsumers_count(c),
            e.is_unsat_class(c),
        )
    };
    let before: Vec<_> = (0..e.facts_by_sub.len()).map(|k| counts(e, k)).collect();
    if apply(o, e, deadline) {
        return true;
    }
    let changed: Vec<_> = (0..e.facts_by_sub.len())
        .map(|k| before.get(k) != Some(&counts(e, k)))
        .collect();
    changed.iter().any(|&v| v) && round(o, e, deadline, Some(&changed))
}

fn apply(o: &InternalOntology, e: &mut WorklistEngine, deadline: Option<Instant>) -> bool {
    round(o, e, deadline, None)
}

fn round(
    o: &InternalOntology,
    e: &mut WorklistEngine,
    deadline: Option<Instant>,
    changed: Option<&[bool]>,
) -> bool {
    let start = Instant::now();
    if deadline.is_some_and(|t| start >= t) {
        return true;
    }
    let signed = build_signed_role_hierarchy(o);
    let mut reverse = vec![Vec::new(); o.vocabulary.num_roles()];
    for i in 0..reverse.len() {
        let r = RoleId::new(u32::try_from(i).expect("id fits u32"));
        for sub in signed.signed_sub_roles(Role::inverse(r)) {
            if !sub.is_inverse() {
                reverse[sub.role_id().index() as usize].push(r);
            }
        }
    }
    let mut paths = Paths {
        e,
        can_join: vec![None; reverse.len()],
        reverse,
        heads: HashMap::new(),
        back: HashMap::new(),
        joins: HashMap::new(),
        chains: HashMap::new(),
    };
    let Some(rows) = paths.scan(changed, deadline) else {
        return true;
    };
    let scan = start.elapsed();
    let n = rows.len();
    drop(paths);
    for (x, d) in rows {
        if deadline.is_some_and(|t| Instant::now() >= t) {
            return true;
        }
        if d.clash {
            e.enqueue_unsat(x);
            continue;
        }
        for b in d.labels {
            e.enqueue_subsumer(x, b);
        }
        for (role, target) in d.edges {
            e.push_fact(ExistentialFact {
                sub: x,
                role,
                target,
            });
        }
    }
    let aborted = if let Some(t) = deadline {
        e.run_until(t)
    } else {
        e.run();
        false
    };
    if std::env::var_os("RUSTDL_TIMING").is_some() {
        eprintln!(
            "WITNESS scan_us={} total_us={} rows={n}",
            scan.as_micros(),
            start.elapsed().as_micros()
        );
    }
    aborted
}

#[cfg(test)]
mod tests {
    use super::apply;
    use crate::{
        build_run_engine_with_reserved,
        tests::{HEADER, class, parse_internal},
    };

    fn check_queries(path: &std::path::Path, queries: &[(&str, &str)]) {
        let o = parse_internal(&std::fs::read_to_string(path).expect("fixture"));
        let (mut e, _) = build_run_engine_with_reserved(&o);
        let id = |s: &str| {
            o.vocabulary
                .class_id(&format!("http://purl.obolibrary.org/obo/{s}"))
                .expect("query class")
        };
        assert!(!apply(&o, &mut e, None));
        for &(sub, sup) in queries {
            if sup == "-" {
                assert!(e.is_unsat_class(id(sub)), "{path:?} {sub}");
            } else {
                assert!(
                    e.subsumers.contains(id(sub), id(sup)),
                    "{path:?} {sub} <= {sup}"
                );
            }
        }
    }

    #[test]
    fn inverse_chain_reverses_legs_and_requires_equivalence() {
        let o = parse_internal(&format!(
            "{HEADER}Ontology(
            InverseObjectProperties(:a :ar)
            InverseObjectProperties(:b :br)
            InverseObjectProperties(:c :cr)
            EquivalentObjectProperties(:br :alias)
            SubObjectPropertyOf(ObjectPropertyChain(:a :b) :c)
            SubObjectPropertyOf(:strict :ar)
            TransitiveObjectProperty(:a)
            SubClassOf(:X ObjectSomeValuesFrom(:alias :Y))
            SubClassOf(:Y ObjectSomeValuesFrom(:ar :Z))
            SubClassOf(:Wrong ObjectSomeValuesFrom(:ar :Mid))
            SubClassOf(:Mid ObjectSomeValuesFrom(:br :Z))
            SubClassOf(ObjectSomeValuesFrom(:cr :Z) :Goal)
            SubClassOf(:N ObjectSomeValuesFrom(:strict :M))
            SubClassOf(:M ObjectSomeValuesFrom(:strict :Z))
            SubClassOf(ObjectSomeValuesFrom(:strict :Z) :Bad)
        )"
        ));
        let map = crate::build_role_super(&o);
        let (mut rules, tseitin, n) = crate::collect_el_rules(&o, &map);
        crate::add_inverse_chains(&o, &mut rules);
        let count = rules.chain_axioms.len();
        crate::add_inverse_chains(&o, &mut rules);
        assert_eq!(count, rules.chain_axioms.len());
        let mut engine = crate::WorklistEngine::new(
            o.vocabulary.num_classes(),
            n,
            rules,
            tseitin,
            crate::freeze_role_super(&map),
            false,
            None,
        );
        engine.seed(&o);
        engine.run();
        let has = |x, y| engine.subsumers.contains(class(&o, x), class(&o, y));
        assert!(has("X", "Goal"));
        assert!(!has("Wrong", "Goal"));
        assert!(!has("N", "Bad"));
    }

    #[test]
    #[ignore = "requires inverse chains, positive and witness switches"]
    fn inverse_chain_four_reductions() {
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/ore-modules");
        for (id, a, b) in [
            ("11196", "CL_1000359", "UBERON_0005636"),
            ("11553", "UBERON_0000056", "UBERON_0005173"),
        ] {
            for (file, x, y) in [("named", a, b), ("core", "UBERON_0002126", "-")] {
                let text = std::fs::read_to_string(dir.join(format!("{id}.{file}.owl"))).unwrap();
                let o = parse_internal(&text);
                let (mut e, _) = build_run_engine_with_reserved(&o);
                assert!(!super::extend(&o, &mut e, None));
                let get = |v: &str| {
                    o.vocabulary
                        .class_id(&format!("http://purl.obolibrary.org/obo/{v}"))
                        .unwrap()
                };
                if y == "-" {
                    assert!(e.is_unsat_class(get(x)));
                } else {
                    assert!(!e.is_unsat_class(get(x)));
                    assert!(e.subsumers.contains(get(x), get(y)));
                }
            }
        }
    }

    #[test]
    fn inverse_path_revisit_uses_new_filler_labels_without_leaking_context() {
        let o = parse_internal(&format!(
            "{HEADER}Ontology(
            InverseObjectProperties(:r :back)
            InverseObjectProperties(:s :rev)
            SubClassOf(:A ObjectSomeValuesFrom(:r :B))
            SubClassOf(:Other ObjectSomeValuesFrom(:r :B))
            SubClassOf(:B ObjectSomeValuesFrom(:s :C))
            SubClassOf(ObjectSomeValuesFrom(:rev :B) :K)
            SubClassOf(ObjectSomeValuesFrom(:s :K) :D)
            SubClassOf(ObjectSomeValuesFrom(:back :A) :P)
            SubClassOf(ObjectIntersectionOf(:P :D) :G)
            SubClassOf(ObjectSomeValuesFrom(:r :G) :H)
        )"
        ));
        let c = |s| class(&o, s);
        let (mut first, _) = build_run_engine_with_reserved(&o);
        assert!(!apply(&o, &mut first, None));
        assert!(first.subsumers.contains(c("B"), c("D")));
        assert!(!first.subsumers.contains(c("A"), c("H")));

        let (mut e, _) = build_run_engine_with_reserved(&o);
        assert!(super::refine(&o, &mut e, Some(std::time::Instant::now())));
        assert!(!super::refine(&o, &mut e, None));
        assert!(e.subsumers.contains(c("A"), c("H")));
        assert!(!e.is_unsat_class(c("A")));
        assert!(!e.subsumers.contains(c("Other"), c("H")));
        assert!(!e.subsumers.contains(c("B"), c("P")));
        assert!(!e.subsumers.contains(c("B"), c("G")));
        assert!(!e.subsumers.contains(c("C"), c("K")));
    }

    #[test]
    #[ignore = "requires RUSTDL_ORE_DIR"]
    fn inverse_path_revisit_ore_bottom() {
        let dir = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        for id in [11196, 11553] {
            let path = dir.join(format!("ore_ont_{id}.owl"));
            let o = parse_internal(&std::fs::read_to_string(path).unwrap());
            let (mut e, _) = build_run_engine_with_reserved(&o);
            let x = o
                .vocabulary
                .class_id("http://purl.obolibrary.org/obo/UBERON_0002126")
                .unwrap();
            assert!(!super::refine(&o, &mut e, None));
            assert!(e.is_unsat_class(x), "{id}");
        }
    }

    #[test]
    fn seven_inverse_path_reductions() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/witness");
        let rows = include_str!("../tests/fixtures/witness/reduced.tsv");
        assert_eq!(rows.lines().count(), 7);
        for row in rows.lines() {
            let (file, query) = row.split_once('\t').unwrap();
            check_queries(&dir.join(file), &[query.split_once('\t').unwrap()]);
        }
    }

    #[test]
    #[ignore = "set RUSTDL_ORE_DIR to the directory containing the two original ORE files"]
    fn all_inverse_path_gaps() {
        let dir = std::path::PathBuf::from(std::env::var_os("RUSTDL_ORE_DIR").unwrap());
        for (i, count) in [("1066", 66), ("11196", 1)] {
            let rows: Vec<_> = include_str!("../tests/fixtures/witness/full.tsv")
                .lines()
                .filter_map(|row| row.split_once('\t'))
                .filter(|(file, _)| *file == i)
                .map(|(_, q)| q.split_once('\t').unwrap())
                .collect();
            assert_eq!(rows.len(), count);
            check_queries(&dir.join(format!("ore_ont_{i}.owl")), &rows);
        }
    }

    #[test]
    fn identical_leaf_contexts_still_roll_up_through_their_own_roles() {
        let o = parse_internal(&format!(
            "{HEADER}Ontology(
            SubObjectPropertyOf(:r :common)
            SubObjectPropertyOf(:s :common)
            InverseObjectProperties(:common :back)
            SubClassOf(:A :Base)
            SubClassOf(:B :Base)
            SubClassOf(:A ObjectSomeValuesFrom(:r :Y))
            SubClassOf(:B ObjectSomeValuesFrom(:s :Y))
            SubClassOf(ObjectSomeValuesFrom(:back :Base) :P)
            SubClassOf(ObjectSomeValuesFrom(:r :P) :First)
            SubClassOf(ObjectSomeValuesFrom(:s :P) :Second)
        )"
        ));
        let c = |s| class(&o, s);
        let (mut e, _) = build_run_engine_with_reserved(&o);
        assert!(apply(&o, &mut e, Some(std::time::Instant::now())));
        assert!(!e.subsumers.contains(c("A"), c("First")));
        assert!(!apply(&o, &mut e, None));
        assert!(e.subsumers.contains(c("A"), c("First")));
        assert!(e.subsumers.contains(c("B"), c("Second")));
        assert!(!e.subsumers.contains(c("A"), c("Second")));
        assert!(!e.subsumers.contains(c("B"), c("First")));
        assert!(!e.subsumers.contains(c("Y"), c("P")));
    }

    #[test]
    fn inverse_labels_never_escape_or_merge_distinct_obligations() {
        let o = parse_internal(&format!(
            "{HEADER}Ontology(
            InverseObjectProperties(:r :ri)
            InverseObjectProperties(:s :si)
            SubClassOf(:A ObjectSomeValuesFrom(:r :Y))
            SubClassOf(:A ObjectSomeValuesFrom(:s :Y))
            SubClassOf(:B ObjectSomeValuesFrom(:r :Y))
            SubClassOf(ObjectSomeValuesFrom(:ri :A) :P)
            SubClassOf(ObjectSomeValuesFrom(:si :A) :Q)
            DisjointClasses(:P :Q)
            SubClassOf(ObjectSomeValuesFrom(:r :P) :Hit)
            SubClassOf(ObjectSomeValuesFrom(:r :Q) :Wrong)
            SubClassOf(ObjectSomeValuesFrom(:s :Q) :Second)
        )"
        ));
        let c = |s| class(&o, s);
        let (mut e, _) = build_run_engine_with_reserved(&o);
        assert!(!e.subsumers.contains(c("A"), c("Hit")));
        assert!(!apply(&o, &mut e, None));
        for head in ["Hit", "Second"] {
            assert!(e.subsumers.contains(c("A"), c(head)));
        }
        assert!(!e.subsumers.contains(c("A"), c("Wrong")));
        assert!(!e.subsumers.contains(c("B"), c("Hit")));
        for head in ["P", "Q"] {
            assert!(!e.subsumers.contains(c("Y"), c(head)));
        }
        for name in ["A", "B", "Y"] {
            assert!(!e.is_unsat_class(c(name)));
        }
    }

    #[test]
    fn inverse_clash_is_rooted_and_directional() {
        for (relation, clash) in [
            ("InverseObjectProperties(:r :ri)", true),
            ("SubObjectPropertyOf(:r :ri)", false),
            ("InverseObjectProperties(:ri :other)", false),
        ] {
            let o = parse_internal(&format!(
                "{HEADER}Ontology(
                {relation}
                SubObjectPropertyOf(:p :r)
                SubClassOf(:A ObjectSomeValuesFrom(:p :Y))
                SubClassOf(:B ObjectSomeValuesFrom(:p :Y))
                SubClassOf(ObjectSomeValuesFrom(:ri :A) :P)
                DisjointClasses(:Y :P)
            )"
            ));
            let (mut e, _) = build_run_engine_with_reserved(&o);
            assert!(!apply(&o, &mut e, None));
            assert_eq!(e.is_unsat_class(class(&o, "A")), clash);
            for name in ["B", "Y", "P"] {
                assert!(!e.is_unsat_class(class(&o, name)));
            }
        }
    }

    #[test]
    fn two_hop_context_requires_the_same_path_and_chain_order() {
        for (chain, hit) in [(":r :s", true), (":s :r", false)] {
            let o = parse_internal(&format!(
                "{HEADER}Ontology(
                SubObjectPropertyOf(ObjectPropertyChain({chain}) :t)
                InverseObjectProperties(:t :ti)
                InverseObjectProperties(:s :si)
                SubClassOf(:A :Base)
                SubClassOf(:Base ObjectSomeValuesFrom(:r :M))
                SubClassOf(:M ObjectSomeValuesFrom(:s :Y))
                SubClassOf(ObjectSomeValuesFrom(:ti :A) :P)
                SubClassOf(ObjectSomeValuesFrom(:si :M) :Q)
                SubClassOf(ObjectIntersectionOf(:P :Q) :Both)
                SubClassOf(ObjectSomeValuesFrom(:s :Both) :Local)
                SubClassOf(ObjectSomeValuesFrom(:r :Local) :Hit)
            )"
            ));
            let c = |s| class(&o, s);
            let (mut e, _) = build_run_engine_with_reserved(&o);
            assert!(!apply(&o, &mut e, None));
            assert_eq!(e.subsumers.contains(c("A"), c("Hit")), hit);
            assert!(!e.subsumers.contains(c("Base"), c("Hit")));
            assert!(!e.subsumers.contains(c("M"), c("Local")));
            assert!(!e.subsumers.contains(c("Y"), c("Both")));
        }
    }
}
