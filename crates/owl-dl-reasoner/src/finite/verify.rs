//! Evaluate every source axiom over concrete sets and relations. No SAT
//! variables, preprocessing flags, saturation answers or blocking assumptions.
use super::{ClassId, Expr, HashMap, HashSet, Instant, Names, Source};

// A nonempty extension of e requires a nonempty extension of the
// returned named class. This implication also holds for a restriction's
// filler even when the filler and subject are different domain elements.
fn necessary(n: &Names, e: &Expr) -> Option<usize> {
    match n.v[e.t].as_str() {
        "ObjectIntersectionOf" => e.a.iter().find_map(|x| necessary(n, x)),
        "ObjectSomeValuesFrom" => necessary(n, &e.a[1]),
        "ObjectMinCardinality" if n.v[e.a[0].t] != "0" => necessary(n, &e.a[2]),
        iri if iri.starts_with('<') && e.a.is_empty() => Some(e.t),
        _ => None,
    }
}

// Derived only from the source document, independently of candidate
// construction. Unlisted class names have empty extension in Model::ext.
pub(super) struct Index {
    always: Vec<usize>,
    by_class: Vec<Vec<usize>>,
    build_us: u128,
}
impl Index {
    pub(super) fn build(n: &Names, axioms: &[Expr], end: Option<Instant>) -> Option<Self> {
        let start = Instant::now();
        let mut always = vec![];
        let mut by_class = vec![Vec::new(); n.v.len()];
        for (i, ax) in axioms.iter().enumerate() {
            if i % 256 == 0 && end.is_some_and(|d| Instant::now() >= d) {
                return None;
            }
            // A subclass inclusion is vacuous for an empty antecedent.
            // Equivalence and disjointness hold if ALL operands are empty.
            let operands = match n.v[ax.t].as_str() {
                "SubClassOf" => &ax.a[..1],
                "EquivalentClasses" | "DisjointClasses" => &ax.a[..],
                _ => {
                    always.push(i);
                    continue;
                }
            };
            if operands.iter().any(|e| necessary(n, e).is_none()) {
                always.push(i);
                continue;
            }
            for key in operands.iter().filter_map(|e| necessary(n, e)) {
                if by_class[key].last() != Some(&i) {
                    by_class[key].push(i);
                }
            }
        }
        Some(Self {
            always,
            by_class,
            build_us: start.elapsed().as_micros(),
        })
    }
    pub(super) fn report(&self, total: usize) {
        eprintln!(
            "VERIFY_INDEX build_us={} always={} guarded={}",
            self.build_us,
            self.always.len(),
            total - self.always.len()
        );
    }
    fn checks(&self, model: &Model) -> impl Iterator<Item = usize> {
        // Rechecking a multi-operand axiom is harmless and avoids a
        // full-size visited bitmap per candidate.
        self.always
            .iter()
            .chain(
                model
                    .classes
                    .iter()
                    .filter_map(|(&k, &mask)| {
                        if mask == 0 {
                            None
                        } else {
                            self.by_class.get(k)
                        }
                    })
                    .flatten(),
            )
            .copied()
    }
}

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
    #[cfg(test)]
    pub(super) fn evaluate(&self, names: &Names, expr: &Expr) -> bool {
        self.holds(names, expr)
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
        let check = |(i, key): (usize, usize)| {
            (i % 256 != 0 || Instant::now() < end) && self.holds(&source.names, &source.axioms[key])
        };
        let valid = match &source.verification {
            Some(index) => index.checks(self).enumerate().all(check),
            None => (0..source.axioms.len()).enumerate().all(check),
        };
        #[cfg(test)]
        if source.verification.is_some() && Instant::now() < end {
            assert_eq!(
                valid,
                source.axioms.iter().all(|ax| self.holds(&source.names, ax))
            );
        }
        if !valid {
            return None;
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

#[cfg(test)]
pub(super) fn check_omissions(source: &Source, model: &Model, index: &Index) {
    let checked: HashSet<_> = index.checks(model).collect();
    for (i, ax) in source.axioms.iter().enumerate() {
        assert!(
            checked.contains(&i) || model.holds(&source.names, ax),
            "failed axiom omitted: {ax:?}"
        );
    }
}
