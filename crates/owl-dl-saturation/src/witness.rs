//! Optional bounded inverse-role inferences. Work against a frozen EL closure.
//! For each x in X choose one y for X <= exists r.M and then one z for
//! M <= exists s.Y. Only the path identifies occurrences. Neither equality
//! nor inequality follows from comparing their class ids. In particular,
//! never insert y's extra labels into M's row, even temporarily.
// Follow the role-chain notation r(x,y), s(y,z) throughout.
#![allow(clippy::many_single_char_names)]
use super::{
    ClassId, ExistentialFact, HashMap, InternalOntology, Role, RoleId, WorklistEngine,
    build_signed_role_hierarchy, has_polarity_axioms,
};
use std::time::Instant;

type Edge = (RoleId, ClassId);
#[derive(Default)]
struct Delta {
    labels: Vec<ClassId>,
    edges: Vec<Edge>,
    clash: bool,
}

struct Paths<'a> {
    e: &'a WorklistEngine,
    reverse: Vec<Vec<RoleId>>,
    heads: HashMap<Edge, Vec<ClassId>>,
    back: HashMap<(ClassId, RoleId), Vec<ClassId>>,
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
        let mut joins = HashMap::new();
        for &idx in &e.facts_by_sub[x.index() as usize] {
            let f = e.facts[idx];
            let roles = joins.entry(f.role).or_insert_with(|| {
                let mut v = Vec::new();
                for &(a, b, c) in &e.rules.chain_axioms {
                    if e.is_sub_role(f.role, b) && self.reverse[r.index() as usize].contains(&a) {
                        v.push(c);
                    }
                    if e.is_sub_role(r, b) && self.reverse[f.role.index() as usize].contains(&a) {
                        v.extend(&self.reverse[c.index() as usize]);
                    }
                }
                v
            });
            for &p in roles.iter() {
                self.fire(p, f.target, &mut h);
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

    fn scan(&mut self, deadline: Option<Instant>) -> Option<Vec<(ClassId, Delta)>> {
        let e = self.e;
        let mut out = Vec::new();
        let mut steps = 0usize;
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
                for &(a, b, c) in &e.rules.chain_axioms {
                    if e.is_sub_role(f.role, a)
                        && self.reverse[f.role.index() as usize].contains(&b)
                        && !e.seen_facts.contains(&(x, c, x))
                    {
                        root.edges.push((c, x));
                    }
                }
                let mut d = Delta::default();
                self.context(x, f.role, &mut d.labels);
                self.close(f.target, &mut d);
                self.roll(x, f.role, &d, &mut root);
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
                    let mut leaf = Delta::default();
                    for j in 0..self.compose(r, g.role).len() {
                        let t = self.compose(r, g.role)[j];
                        self.context(x, t, &mut leaf.labels);
                    }
                    if leaf.labels.is_empty() {
                        continue;
                    }
                    self.context(m, g.role, &mut leaf.labels);
                    self.close(g.target, &mut leaf);
                    let mut mid = Delta::default();
                    self.roll(m, g.role, &leaf, &mut mid);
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
    apply(o, e, deadline)
}

fn apply(o: &InternalOntology, e: &mut WorklistEngine, deadline: Option<Instant>) -> bool {
    let start = Instant::now();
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
        reverse,
        heads: HashMap::new(),
        back: HashMap::new(),
        chains: HashMap::new(),
    };
    let Some(rows) = paths.scan(deadline) else {
        return true;
    };
    let scan = start.elapsed();
    let n = rows.len();
    drop(paths);
    for (x, d) in rows {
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
