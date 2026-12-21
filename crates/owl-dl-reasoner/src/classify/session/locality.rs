//! Indexed bottom-locality extraction adapted from the #777 pilot.
//! A trigger is a sufficient set of names for retaining an axiom. We
//! over-include unknown constructs. Built-ins keep their fixed meaning.
use super::Comp;
use horned_owl::model::{
    ClassExpression as CE, Component, ObjectPropertyExpression, RcStr, SubObjectPropertyExpression,
};
use std::collections::HashMap;

const TOP_OP: &str = "http://www.w3.org/2002/07/owl#topObjectProperty";
const BOT_OP: &str = "http://www.w3.org/2002/07/owl#bottomObjectProperty";
const TOP_DP: &str = "http://www.w3.org/2002/07/owl#topDataProperty";
const BOT_DP: &str = "http://www.w3.org/2002/07/owl#bottomDataProperty";
const THING: &str = "http://www.w3.org/2002/07/owl#Thing";
const NOTHING: &str = "http://www.w3.org/2002/07/owl#Nothing";
fn always_in(iri: &str) -> bool {
    iri == TOP_OP || iri == BOT_OP || iri == TOP_DP || iri == BOT_DP || iri == THING
}

/// A monotone DNF over IRIs: the expression is NOT provably ⊥ under ⊥-locality
/// w.r.t. Σ iff some conjunct's IRIs are all in Σ. `vec![vec![]]` = always
/// non-⊥; `vec![]` = always ⊥. Conservative: anything not understood is "true".
type Dnf = Vec<Vec<String>>;
fn d_true() -> Dnf {
    vec![vec![]]
}
fn d_sym(s: &str) -> Dnf {
    if always_in(s) {
        d_true()
    } else {
        vec![vec![s.to_string()]]
    }
}
fn d_and(a: &Dnf, b: &Dnf) -> Dnf {
    let mut out = Vec::new();
    for x in a {
        for y in b {
            let mut z = x.clone();
            z.extend(y.iter().cloned());
            z.sort();
            z.dedup();
            out.push(z);
            if out.len() > 64 {
                return d_true(); // cap: conservative
            }
        }
    }
    out
}
fn ope_iri(o: &ObjectPropertyExpression<RcStr>) -> &str {
    match o {
        ObjectPropertyExpression::ObjectProperty(p)
        | ObjectPropertyExpression::InverseObjectProperty(p) => p.0.as_ref(),
    }
}
fn nonbot(ce: &CE<RcStr>) -> Dnf {
    match ce {
        CE::Class(c) => {
            let iri: &str = c.0.as_ref();
            if iri == NOTHING { vec![] } else { d_sym(iri) }
        }
        CE::ObjectIntersectionOf(cs) => {
            let mut acc = d_true();
            for c in cs {
                acc = d_and(&acc, &nonbot(c));
            }
            acc
        }
        CE::ObjectUnionOf(cs) => {
            let mut acc = Vec::new();
            for c in cs {
                acc.extend(nonbot(c));
            }
            if acc.len() > 64 { d_true() } else { acc }
        }
        CE::ObjectSomeValuesFrom { ope, bce } => d_and(&d_sym(ope_iri(ope)), &nonbot(bce)),
        CE::ObjectHasValue { ope, .. } | CE::ObjectHasSelf(ope) => d_sym(ope_iri(ope)),
        CE::ObjectMinCardinality { n, ope, bce } | CE::ObjectExactCardinality { n, ope, bce } => {
            if *n >= 1 {
                d_and(&d_sym(ope_iri(ope)), &nonbot(bce))
            } else {
                d_true()
            }
        }
        CE::DataSomeValuesFrom { dp, .. } | CE::DataHasValue { dp, .. } => d_sym(dp.0.as_ref()),
        CE::DataMinCardinality { n, dp, .. } | CE::DataExactCardinality { n, dp, .. } => {
            if *n >= 1 {
                d_sym(dp.0.as_ref())
            } else {
                d_true()
            }
        }
        _ => d_true(),
    }
}
fn is_thing(ce: &CE<RcStr>) -> bool {
    matches!(ce, CE::Class(c) if { let i: &str = c.0.as_ref(); i == THING })
}
/// Keep the axiom as soon as every name of any one trigger is present.
fn triggers(c: &Comp) -> Dnf {
    use Component as C;
    let one = |s: &str| d_sym(s);
    match c {
        C::SubClassOf(a) => {
            if is_thing(&a.sup) {
                vec![]
            } else {
                nonbot(&a.sub)
            }
        }
        C::EquivalentClasses(a) => {
            let mut acc = Vec::new();
            for x in &a.0 {
                acc.extend(nonbot(x));
            }
            acc
        }
        C::DisjointClasses(a) => {
            let ds: Vec<Dnf> = a.0.iter().map(nonbot).collect();
            let mut acc = Vec::new();
            if ds.len() <= 12 {
                for i in 0..ds.len() {
                    for j in i + 1..ds.len() {
                        acc.extend(d_and(&ds[i], &ds[j]));
                    }
                }
            } else {
                for d in ds {
                    acc.extend(d);
                }
            }
            acc
        }
        C::SubObjectPropertyOf(a) => match &a.sub {
            SubObjectPropertyExpression::ObjectPropertyExpression(o) => one(ope_iri(o)),
            SubObjectPropertyExpression::ObjectPropertyChain(ch) => {
                let mut acc = d_true();
                for o in ch {
                    acc = d_and(&acc, &one(ope_iri(o)));
                }
                acc
            }
        },
        C::ObjectPropertyDomain(a) => {
            if is_thing(&a.ce) {
                vec![]
            } else {
                one(ope_iri(&a.ope))
            }
        }
        C::ObjectPropertyRange(a) => {
            if is_thing(&a.ce) {
                vec![]
            } else {
                one(ope_iri(&a.ope))
            }
        }
        C::DataPropertyDomain(a) => {
            if is_thing(&a.ce) {
                vec![]
            } else {
                one(a.dp.0.as_ref())
            }
        }
        C::FunctionalObjectProperty(a) => one(ope_iri(&a.0)),
        C::InverseFunctionalObjectProperty(a) => one(ope_iri(&a.0)),
        C::TransitiveObjectProperty(a) => one(ope_iri(&a.0)),
        C::SymmetricObjectProperty(a) => one(ope_iri(&a.0)),
        C::AsymmetricObjectProperty(a) => one(ope_iri(&a.0)),
        C::IrreflexiveObjectProperty(a) => one(ope_iri(&a.0)),
        C::FunctionalDataProperty(a) => one(a.0.0.as_ref()),
        C::DataPropertyRange(a) => one(a.dp.0.as_ref()),
        C::SubDataPropertyOf(a) => one(a.sub.0.as_ref()),
        C::InverseObjectProperties(a) => {
            let mut acc = one(a.0.0.as_ref());
            acc.extend(one(a.1.0.as_ref()));
            acc
        }
        C::EquivalentObjectProperties(a) => a.0.iter().flat_map(|p| one(ope_iri(p))).collect(),
        C::DisjointObjectProperties(a) => a.0.iter().flat_map(|p| one(ope_iri(p))).collect(),
        C::EquivalentDataProperties(a) => a.0.iter().flat_map(|p| one(p.0.as_ref())).collect(),
        C::DisjointDataProperties(a) => a.0.iter().flat_map(|p| one(p.0.as_ref())).collect(),
        _ => d_true(), // ABox, HasKey, DisjointUnion, reflexive, datatype defs, rules: global
    }
}

struct Rule {
    component: Comp,
    entities: Vec<usize>,
    terms: Vec<Vec<usize>>,
}

// A fresh lowering may erase a declaration or use one role vocabulary
// for data and object properties. Check source-level types as well.
#[derive(Default)]
struct EntityTypes {
    seen: HashMap<String, &'static str>,
    conflict: bool,
}

macro_rules! record_kind {
    ($method:ident, $kind:ident) => {
        fn $method(&mut self, entity: &horned_owl::model::$kind<RcStr>) {
            let iri: &str = entity.0.as_ref();
            let kind = stringify!($kind);
            if let Some(old) = self.seen.get(iri) {
                self.conflict |= *old != kind;
            } else {
                self.seen.insert(iri.to_owned(), kind);
            }
        }
    };
}

impl horned_owl::visitor::immutable::Visit<RcStr> for EntityTypes {
    record_kind!(visit_class, Class);
    record_kind!(visit_named_individual, NamedIndividual);
    record_kind!(visit_object_property, ObjectProperty);
    record_kind!(visit_data_property, DataProperty);
    record_kind!(visit_annotation_property, AnnotationProperty);
    record_kind!(visit_datatype, Datatype);
}

/// Session-local symbols never refer to a particular lowering's integer IDs.
#[derive(Default)]
pub(super) struct Index {
    pub(super) requires_full_conversion: bool,
    symbols: HashMap<String, usize>,
    types: EntityTypes,
    rules: Vec<Rule>,
    retirements: usize,
    compaction_limit: usize,
    watch: Vec<Vec<(usize, usize)>>,
    globals: Vec<usize>,
    declarations: HashMap<usize, Vec<Comp>>,
    pub(super) signatures: Vec<Vec<usize>>,
}

impl Index {
    pub(super) fn len(&self) -> usize {
        self.rules.len()
    }

    fn symbol(&mut self, name: &str) -> usize {
        if let Some(&id) = self.symbols.get(name) {
            return id;
        }
        let id = self.watch.len();
        self.watch.push(Vec::new());
        self.symbols.insert(name.to_owned(), id);
        id
    }

    pub(super) fn type_conflict(&self) -> bool {
        self.types.conflict
    }

    pub(super) fn add(&mut self, component: &Comp) {
        use horned_owl::visitor::immutable::Walk;
        self.requires_full_conversion |= !super::independent(component);
        let mut walk = Walk::new(std::mem::take(&mut self.types));
        walk.component(component);
        self.types = walk.into_visit();
        use Component as C;
        let decl: Option<&str> = match component {
            C::DeclareClass(d) => Some(d.0.0.as_ref()),
            C::DeclareObjectProperty(d) => Some(d.0.0.as_ref()),
            C::DeclareNamedIndividual(d) => Some(d.0.0.as_ref()),
            _ => None,
        };
        if let Some(name) = decl {
            let id = self.symbol(name);
            self.declarations
                .entry(id)
                .or_default()
                .push(component.clone());
            return;
        }
        if !crate::justify::is_logical(component) {
            return;
        }
        let entities = crate::justify::component_entities(component)
            .iter()
            .map(|n| self.symbol(n))
            .collect();
        let id = self.rules.len();
        let mut terms = Vec::new();
        for term in triggers(component) {
            if term.is_empty() {
                self.globals.push(id);
            }
            let mut ids = Vec::new();
            for name in term {
                let sym = self.symbol(&name);
                self.watch[sym].push((id, terms.len()));
                ids.push(sym);
            }
            terms.push(ids);
        }
        self.rules.push(Rule {
            component: component.clone(),
            entities,
            terms,
        });
    }

    // Until the first delta axiom fires the old module is unchanged, even
    // for a batch. Test each delta trigger against the old fixed point.
    pub(super) fn affected(&self, first: usize, signature: &[usize]) -> bool {
        self.rules[first..].iter().any(|rule| {
            rule.terms
                .iter()
                .any(|term| term.iter().all(|sym| signature.binary_search(sym).is_ok()))
        })
    }

    pub(super) fn include(
        &self,
        module: &mut super::Onto,
        axioms: &std::collections::HashSet<usize>,
        symbols: &std::collections::HashSet<usize>,
    ) {
        use horned_owl::model::MutableOntology;
        for &idx in axioms {
            module.insert(self.rules[idx].component.clone());
        }
        for sym in symbols {
            if let Some(decls) = self.declarations.get(sym) {
                for decl in decls {
                    module.insert(decl.clone());
                }
            }
        }
    }

    pub(super) fn extract(&mut self, subject: Option<&str>, scratch: &mut Scratch) -> Vec<usize> {
        if let Some(name) = subject {
            scratch.queue.push(self.symbol(name));
        }
        scratch.seen.resize(self.watch.len(), false);
        scratch.fired.resize(self.rules.len(), false);
        scratch.axioms.clear();
        for &id in &self.globals {
            scratch.fire(id, &self.rules[id]);
        }
        let mut signature = Vec::new();
        while let Some(sym) = scratch.queue.pop() {
            if scratch.seen[sym] {
                continue;
            }
            scratch.seen[sym] = true;
            signature.push(sym);
            for &(id, t) in &self.watch[sym] {
                let rule = &self.rules[id];
                if !scratch.fired[id] && rule.terms[t].iter().all(|&s| scratch.seen[s]) {
                    scratch.fire(id, rule);
                }
            }
        }
        for &s in &signature {
            scratch.seen[s] = false;
        }
        for &id in &scratch.axioms {
            scratch.fired[id] = false;
        }
        signature.sort_unstable();
        signature
    }
}

#[derive(Default)]
pub(super) struct Scratch {
    seen: Vec<bool>,
    fired: Vec<bool>,
    queue: Vec<usize>,
    pub(super) axioms: Vec<usize>,
}
impl Scratch {
    fn fire(&mut self, id: usize, rule: &Rule) {
        self.fired[id] = true;
        self.axioms.push(id);
        self.queue.extend_from_slice(&rule.entities);
    }
}

use super::{Classification, Rebuild, Retraction};

impl Index {
    // Deleting an occurrence must unlink only that occurrence. Two annotated
    // axioms may have the same logical component. Keep the rule array dense
    // and repair every reference to the rule moved into the vacant slot.
    fn unlink(&mut self, sym: usize, c: &Comp) -> Result<Vec<Vec<usize>>, Rebuild> {
        let id = self.watch[sym]
            .iter()
            .find(|&&(id, _)| self.rules[id].component == *c)
            .ok_or(Rebuild::Removal)?
            .0;
        let removed = self.rules.swap_remove(id);
        for term in &removed.terms {
            for &key in term {
                self.watch[key].retain(|&(i, _)| i != id);
            }
        }
        let last = self.rules.len();
        if let Some(moved) = self.rules.get(id) {
            for term in &moved.terms {
                if term.is_empty() {
                    for old in &mut self.globals {
                        if *old == last {
                            *old = id;
                        }
                    }
                }
                for &key in term {
                    for (old, _) in &mut self.watch[key] {
                        if *old == last {
                            *old = id;
                        }
                    }
                }
            }
        }
        Ok(removed.terms)
    }

    pub(super) fn retract(&mut self, deleted: &[&Comp]) -> Result<Retraction, Rebuild> {
        let mut change = Retraction::default();
        for &c in deleted {
            use Component as C;
            match c {
                C::SubClassOf(_)
                | C::EquivalentClasses(_)
                | C::DisjointClasses(_)
                | C::SubObjectPropertyOf(_)
                | C::TransitiveObjectProperty(_) => {
                    // advance only retracts from an independently convertible
                    // base. Role triggers use the sub-role, both chain members
                    // (deduplicated), or the transitive role itself.
                    let terms = triggers(c);
                    if terms.is_empty() || terms.iter().any(Vec::is_empty) {
                        return Err(Rebuild::Removal);
                    }
                    // Find one occurrence by any trigger, then unlink all its terms.
                    // A global term would also require editing the empty module.
                    let sym = self.symbol(&terms[0][0]);
                    change.logical = true;
                    change.dirty.resize(self.watch.len(), false);
                    for term in self.unlink(sym, c)? {
                        if let [s] = term.as_slice() {
                            change.dirty[*s] = true;
                        } else {
                            change.conjunctions.push(term);
                        }
                    }
                    // Role-only edits cannot retire class rows. Avoid scanning
                    // the entire rule set for live class names on that path.
                    if !matches!(
                        c,
                        C::SubObjectPropertyOf(_) | C::TransitiveObjectProperty(_)
                    ) {
                        for name in crate::justify::component_entities(c) {
                            change.candidates.insert(self.symbol(&name));
                        }
                    }
                }
                C::DeclareClass(d) => {
                    let sym = self.symbol(d.0.0.as_ref());
                    let decls = self.declarations.get_mut(&sym).ok_or(Rebuild::Removal)?;
                    let pos = decls.iter().position(|x| x == c).ok_or(Rebuild::Removal)?;
                    decls.swap_remove(pos);
                    if decls.is_empty() {
                        self.declarations.remove(&sym);
                    }
                    change.candidates.insert(sym);
                }
                C::AnnotationAssertion(_)
                | C::DeclareAnnotationProperty(_)
                | C::OntologyAnnotation(_)
                | C::OntologyID(_)
                | C::DocIRI(_) => continue,
                _ => return Err(Rebuild::Removal),
            }
            // Symbols and conservative type history survive until rebuild.
            self.retirements += 1;
        }
        Ok(change)
    }

    pub(super) fn finish_retraction(
        &self,
        change: &mut Retraction,
        first: usize,
        result: &Classification,
    ) -> Result<(), Rebuild> {
        if self.type_conflict() {
            return Err(Rebuild::EntityType);
        }
        if change.logical {
            change.dirty.resize(self.watch.len(), false);
            // A single signature scan suffices for all named triggers in a
            // large release. Keep the full conjunction test for other terms.
            for (offset, rule) in self.rules[first..].iter().enumerate() {
                if rule.terms.iter().any(|t| t.len() != 1) {
                    break;
                }
                change.skip = offset + 1;
                for t in &rule.terms {
                    change.dirty[t[0]] = true;
                }
            }
        }
        change
            .candidates
            .retain(|id| !self.declarations.contains_key(id));
        if change.candidates.is_empty() {
            return Ok(());
        }
        // A missing declaration alone never retires a still referenced name.
        let mut live = vec![false; self.watch.len()];
        for rule in &self.rules {
            for &id in &rule.entities {
                live[id] = true;
            }
        }
        for (i, name) in result.classes.iter().enumerate() {
            if let Some(id) = self.symbols.get(name)
                && change.candidates.contains(id)
                && !live[*id]
            {
                change.gone.insert(i);
            }
        }
        Ok(())
    }
}

impl Index {
    // Deletion counts alone miss new annotation properties in successive
    // snapshots. Include both interned symbols and source-level types.
    pub(super) fn key_count(&self) -> usize {
        self.symbols.len() + self.types.seen.len()
    }

    pub(super) fn set_compaction_limit(&mut self) {
        let live = self.key_count();
        self.compaction_limit = live.saturating_add((live / 4).max(256));
    }

    pub(super) fn needs_compaction(&self) -> bool {
        self.key_count() > self.compaction_limit || self.retirements > self.rules.len().max(4096)
    }
}
#[cfg(test)]
impl Index {
    pub(super) fn retirement_count(&self) -> usize {
        self.retirements
    }

    pub(super) fn check_links(&self) {
        let mut expected = vec![Vec::<(usize, usize)>::new(); self.watch.len()];
        for (id, rule) in self.rules.iter().enumerate() {
            for (t, term) in rule.terms.iter().enumerate() {
                for &s in term {
                    expected[s].push((id, t));
                }
            }
        }
        for (e, w) in expected.iter_mut().zip(&self.watch) {
            e.sort_unstable();
            let mut got = w.clone();
            got.sort_unstable();
            assert_eq!(*e, got);
        }
    }
}
