//! Evaluate every source axiom over concrete sets and relations. No SAT
//! variables, preprocessing flags, saturation answers or blocking assumptions.
use super::{ClassId, Expr, HashMap, HashSet, Instant, Names, Source};

pub(super) struct Model {
    pub(super) size: usize,
    pub(super) classes: HashMap<usize, u32>,
    pub(super) edges: HashMap<(usize, usize), u32>,
    pub(super) individuals: HashMap<usize, usize>,
}
impl Model {
    fn all(&self) -> u32 {
        (1 << self.size) - 1
    }
    fn row(&self, n: &Names, p: usize, i: usize) -> u32 {
        if n.v[p] == "owl:topObjectProperty" {
            self.all()
        } else {
            self.edges.get(&(p, i)).copied().unwrap_or(0)
        }
    }
    fn image(&self, n: &Names, p: usize, mut set: u32) -> u32 {
        let mut out = 0;
        while set != 0 {
            out |= self.row(n, p, set.trailing_zeros() as usize);
            set &= set - 1;
        }
        out
    }
    fn ext(&self, names: &Names, expr: &Expr) -> u32 {
        let args = &expr.a;
        match names.v[expr.t].as_str() {
            "owl:Nothing" => 0,
            "owl:Thing" => self.all(),
            "ObjectIntersectionOf" => args
                .iter()
                .fold(self.all(), |set, item| set & self.ext(names, item)),
            "ObjectUnionOf" => args.iter().fold(0, |set, item| set | self.ext(names, item)),
            "ObjectComplementOf" => self.all() ^ self.ext(names, &args[0]),
            op @ ("ObjectSomeValuesFrom" | "ObjectMaxCardinality" | "ObjectMinCardinality") => {
                let (threshold, role, filler_expr) = if args.len() == 2 {
                    (1, args[0].t, &args[1])
                } else {
                    (
                        names.v[args[0].t]
                            .parse::<u32>()
                            .expect("source cardinality"),
                        args[1].t,
                        &args[2],
                    )
                };
                let filler = self.ext(names, filler_expr);
                let mut set = 0;
                for i in 0..self.size {
                    let count = (self.row(names, role, i) & filler).count_ones();
                    if if op == "ObjectMaxCardinality" {
                        count <= threshold
                    } else {
                        count >= threshold
                    } {
                        set |= 1 << i;
                    }
                }
                set
            }
            _ => self.classes.get(&expr.t).copied().unwrap_or(0),
        }
    }
    fn holds(&self, names: &Names, expr: &Expr) -> bool {
        let args = &expr.a;
        let op = names.v[expr.t].as_str();
        let role = args[0].t;
        match op {
            "ClassAssertion" => self
                .individuals
                .get(&args[1].t)
                .is_some_and(|&i| i < self.size && self.ext(names, &args[0]) & (1 << i) != 0),
            "SubClassOf" => self.ext(names, &args[0]) & !self.ext(names, &args[1]) == 0,
            "EquivalentClasses" => {
                let extension = self.ext(names, &args[0]);
                args[1..]
                    .iter()
                    .all(|item| self.ext(names, item) == extension)
            }
            "DisjointClasses" => {
                let mut seen = 0;
                args.iter().all(|item| {
                    let extension = self.ext(names, item);
                    let disjoint = seen & extension == 0;
                    seen |= extension;
                    disjoint
                })
            }
            _ => (0..self.size).all(|i| {
                let row = self.row(names, role, i);
                match op {
                    "ObjectPropertyDomain" => row == 0 || self.ext(names, &args[1]) & (1 << i) != 0,
                    "ObjectPropertyRange" => row & !self.ext(names, &args[1]) == 0,
                    "TransitiveObjectProperty" => self.image(names, role, row) & !row == 0,
                    "IrreflexiveObjectProperty" => row & (1 << i) == 0,
                    "EquivalentObjectProperties" => row == self.row(names, args[1].t, i),
                    "InverseObjectProperties" | "SymmetricObjectProperty" => {
                        let inverse = if op == "SymmetricObjectProperty" {
                            role
                        } else {
                            args[1].t
                        };
                        (0..self.size)
                            .all(|j| ((row >> j) & 1) == ((self.row(names, inverse, j) >> i) & 1))
                    }
                    "SubObjectPropertyOf" => {
                        let targets = if names.v[role] == "ObjectPropertyChain" {
                            args[0]
                                .a
                                .iter()
                                .fold(1 << i, |set, property| self.image(names, property.t, set))
                        } else {
                            row
                        };
                        targets & !self.row(names, args[1].t, i) == 0
                    }
                    _ => false,
                }
            }),
        }
    }
    pub(super) fn check(
        &self,
        source: &Source,
        root: usize,
        end: Instant,
    ) -> Option<HashSet<ClassId>> {
        let start = Instant::now();
        let valid = self.valid(source, root, end);
        source.verify.record(start);
        valid?;
        let t = Instant::now();
        let result = self.publish(source, root, end);
        source.publish.record(t);
        result
    }
    fn valid(&self, source: &Source, root: usize, end: Instant) -> Option<()> {
        if !(1..=16).contains(&self.size)
            || self.classes.get(&root).copied().unwrap_or_default() & 1 == 0
        {
            return None;
        }
        if self.classes.values().any(|&v| v & !self.all() != 0)
            || self
                .edges
                .iter()
                .any(|(&(_, i), &v)| i >= self.size || v & !self.all() != 0)
        {
            return None;
        }
        for (i, x) in source.axioms.iter().enumerate() {
            if (i % 256 == 0 && Instant::now() >= end) || !self.holds(&source.names, x) {
                return None;
            }
        }
        if Instant::now() >= end {
            return None;
        }
        Some(())
    }
    // Called only after the complete interpretation passed verification.
    fn publish(&self, source: &Source, root: usize, end: Instant) -> Option<HashSet<ClassId>> {
        let id = *source.ids.get(&root)?;
        let mut rows = vec![HashSet::new(); self.size];
        for (name, &bits) in &self.classes {
            if let Some(&class) = source.ids.get(name) {
                let mut mask = bits;
                while mask != 0 {
                    rows[mask.trailing_zeros() as usize].insert(class);
                    mask &= mask - 1;
                }
            }
        }
        let mut e = source
            .evidence
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        e.elements += rows.len();
        for row in &rows {
            for class in row {
                if Instant::now() >= end {
                    return Some(e.rows.get(&id).unwrap_or(&rows[0]).clone());
                }
                if let Some(previous) = e.rows.get_mut(class) {
                    let before = previous.len();
                    previous.retain(|c| row.contains(c));
                    let removed = before - previous.len();
                    e.entries -= removed;
                    e.updates += 1;
                } else if e.entries + row.len() <= 2_000_000 {
                    e.entries += row.len();
                    e.rows.insert(*class, row.clone());
                }
            }
        }
        Some(e.rows.get(&id).unwrap_or(&rows[0]).clone())
    }
}
