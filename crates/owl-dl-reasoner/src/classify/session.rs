//! Opt-in, in-memory EL classification for a sequence of committed revisions.
//! Experimental API. Types and update policies may change between releases.
//! Eligible edits reuse unchanged bottom-locality modules. Other edits use the
//! regular classifier, including its uncertainty and dropped-axiom reporting.
//! The caller supplies the resolved import closure and keeps engine settings
//! fixed for the session. Source annotations participate in edit identity.
mod locality;
mod receipt;
use receipt::Changes;
pub use receipt::{Receipt, Taxonomy};
mod revision;
use revision::Retraction;

use super::{
    Classification, EntailmentMatrix, InternalOntology, ReasonError, ReportedClasses,
    classify_top_down_internal, convert_ontology, is_pure_el,
};
use horned_owl::model::{
    Build, ClassExpression as Ce, Component, DeclareClass, MutableOntology,
    ObjectPropertyExpression, RcStr,
};
use horned_owl::ontology::set::SetOntology;
use locality::{Index, Scratch};
use std::collections::{HashMap, HashSet};

type Onto = SetOntology<RcStr>;
type Comp = Component<RcStr>;

/// Reason a committed edit used fresh classification.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Rebuild {
    /// A removal could not use the incremental path.
    Removal,
    /// The previous classification or index could not support reuse.
    NoCleanBase,
    /// The fully lowered revision is outside the pure EL fragment.
    Fragment,
    /// Conversion dropped or approximated input.
    Conversion,
    /// An IRI occurs in incompatible entity positions.
    EntityType,
    /// Unsupported addition, including role edits on bases requiring full conversion.
    Unsupported,
    /// A trigger fires even in the module of the empty signature.
    Global,
    /// More than half the logical axioms would be reclassified.
    LargeModule,
    /// Module classification failed a completeness or signature check.
    Module,
}

/// How a revision was classified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum Update {
    /// Full classification, with the reason reuse was declined.
    Fresh(Rebuild),
    /// Only affected rows were reclassified. Retired names are also removed.
    Local {
        /// Work count including new subjects and any recomputed before retirement.
        subjects: usize,
        /// Logical axioms in the union of their modules.
        axioms: usize,
    },
}

/// Experimental Rust API with an unstable interface.
/// A private source revision and its public named-class taxonomy.
/// No session state is built by ordinary classification.
pub struct ElSession {
    last: Option<Receipt>,
    changes: Changes,
    source: Onto,
    result: Classification,
    index: Option<Index>,
    #[cfg(test)]
    check_fresh: bool,
    #[cfg(test)]
    delta_updates: usize,
}

fn eligible(o: &InternalOntology) -> Result<(), Rebuild> {
    if !o.dropped.is_empty()
        || o.universal_role_folds != 0
        || o.nonsimple_out_of_profile != 0
        || o.dkey_split_risk_keys != 0
        || !o.collapsed_operands.is_empty()
        || !o.capacity_folds.is_empty()
        || o.complex_disjoint.is_some()
        || o.rules.total != 0
    {
        return Err(Rebuild::Conversion);
    }
    if !is_pure_el(o) {
        return Err(Rebuild::Fragment);
    }
    let v = &o.vocabulary;
    if v.classes()
        .any(|(_, s)| v.role_id(s).is_some() || v.individual_id(s).is_some())
        || v.roles().any(|(_, s)| v.individual_id(s).is_some())
    {
        return Err(Rebuild::EntityType);
    }
    Ok(())
}

fn clean(c: &Classification) -> bool {
    let stats = c.stats();
    stats.pure_el_mode
        && !stats.inconsistent
        && c.completeness_guaranteed()
        && stats.dropped.is_empty()
        && !stats.consistency_undetermined
        && !stats.universal_role_ordinary
        && !stats.data_case_split_risk
}

fn allowed(c: &Comp) -> bool {
    fn el(x: &Ce<RcStr>) -> bool {
        match x {
            Ce::Class(_) => true,
            Ce::ObjectIntersectionOf(xs) => xs.iter().all(el),
            Ce::ObjectSomeValuesFrom {
                ope: ObjectPropertyExpression::ObjectProperty(r),
                bce,
            } => {
                !matches!(
                    r.0.as_ref(),
                    owl_dl_core::top_bottom_roles::OWL_TOP_OBJECT_PROPERTY
                        | owl_dl_core::top_bottom_roles::OWL_BOTTOM_OBJECT_PROPERTY
                ) && el(bce)
            }
            _ => false,
        }
    }
    match c {
        // Metadata and declarations still enter the source and type index.
        c if !crate::justify::is_logical(c) => true,
        Component::SubClassOf(a) => el(&a.sub) && el(&a.sup),
        Component::EquivalentClasses(a) => a.0.iter().all(el),
        Component::DisjointClasses(a) => a.0.iter().all(|x| matches!(x, Ce::Class(_))),
        _ => false,
    }
}

// A clean EL classification alone is insufficient: e.g. a previously bare
// symmetric role may become observable through a new existential. Restrict
// the base to the same component-local class language as the delta plus
// ordinary named inclusions, binary chains and transitivity. Binary chains need
// no synthetic intermediate roles. These role axioms cannot introduce
// new class names or interact with number restrictions, range, data, keys,
// or inverse readers here. Never extend this whitelist from is_pure_el alone.
fn independent(c: &Comp) -> bool {
    use ObjectPropertyExpression::ObjectProperty as Named;
    use horned_owl::model::SubObjectPropertyExpression as Sub;
    let ordinary = |r: &ObjectPropertyExpression<RcStr>| {
        matches!(r, Named(p) if !matches!(p.0.as_ref(),
            owl_dl_core::top_bottom_roles::OWL_TOP_OBJECT_PROPERTY |
            owl_dl_core::top_bottom_roles::OWL_BOTTOM_OBJECT_PROPERTY))
    };
    match c {
        Component::TransitiveObjectProperty(a) => ordinary(&a.0),
        Component::SubObjectPropertyOf(a) => {
            ordinary(&a.sup)
                && match &a.sub {
                    Sub::ObjectPropertyExpression(r) => ordinary(r),
                    Sub::ObjectPropertyChain(rs) => rs.len() == 2 && rs.iter().all(ordinary),
                }
        }
        _ => allowed(c),
    }
}

// Bound retained signatures even for dense taxonomies. Fresh classification
// remains available when this optional accelerator would cost too much.
const MAX_ENTRIES: usize = 16_000_000;
fn build_index(source: &Onto, c: &Classification) -> Option<Index> {
    if !clean(c) {
        return None;
    }
    let mut index = Index::default();
    for ax in source {
        // Deep inputs retain the ordinary stack-protected classifier.
        if owl_dl_core::nesting::component_depth(&ax.component) > 128 {
            return None;
        }
        index.add(&ax.component);
    }
    if index.type_conflict() {
        return None;
    }
    let mut scratch = Scratch::default();
    let mut entries = 0;
    for name in c.classes() {
        let sig = index.extract(Some(name), &mut scratch);
        entries += sig.len();
        if entries > MAX_ENTRIES {
            return None;
        }
        index.signatures.push(sig);
    }
    index.set_compaction_limit();
    Some(index)
}

impl ElSession {
    /// Classify the initial revision. Ineligible inputs retain a fresh result.
    ///
    /// # Errors
    /// Returns the ordinary conversion or reasoning error.
    pub fn new(source: Onto) -> Result<Self, ReasonError> {
        let internal = convert_ontology(&source)?;
        let (result, index) = Self::fresh(&source, &internal)?;
        Ok(Self {
            last: None,
            changes: Changes::default(),
            source,
            result,
            index,
            #[cfg(test)]
            check_fresh: false,
            #[cfg(test)]
            delta_updates: 0,
        })
    }

    fn fresh(
        source: &Onto,
        internal: &InternalOntology,
    ) -> Result<(Classification, Option<Index>), ReasonError> {
        let mut result = classify_top_down_internal(internal, None, None)?;
        let index = eligible(internal)
            .ok()
            .and_then(|()| build_index(source, &result));
        if index.is_some() && matches!(result.entailed, EntailmentMatrix::Dense(_)) {
            result.entailed = EntailmentMatrix::Sparse(
                (0..result.classes.len())
                    .map(|i| {
                        result
                            .entailed
                            .row_ascending(i)
                            .into_iter()
                            .map(|j| u32::try_from(j).expect("class index"))
                            .collect()
                    })
                    .collect(),
            );
        }
        Ok((result, index))
    }

    /// Exact committed source, including declarations and annotations.
    /// Use this to validate a proposed delta against the current revision.
    #[must_use]
    pub fn source(&self) -> &SetOntology<RcStr> {
        &self.source
    }

    /// The committed taxonomy. After a local update the work counters are
    /// those of the module run. Query methods cover the entire revision.
    #[must_use]
    pub fn classification(&self) -> &Classification {
        &self.result
    }

    /// Add a batch to the current revision, including any new declarations.
    ///
    /// # Errors
    /// A conversion or reasoning error leaves the old revision committed.
    pub fn add(&mut self, additions: &Onto) -> Result<Update, ReasonError> {
        self.apply(additions, &Onto::new())
    }

    /// Apply exact source removals first, then additions. On independent EL
    /// bases, subclass, equivalence and named disjointness removals can reuse
    /// unaffected modules when their triggers are non-global.
    /// Named role inclusions, binary chains and transitivity over ordinary
    /// named roles can also be added and removed locally on those bases.
    /// Other logical removals rebuild. No partial result is exposed.
    ///
    /// # Errors
    /// A conversion or reasoning error rolls back the source delta.
    pub fn apply(&mut self, additions: &Onto, removals: &Onto) -> Result<Update, ReasonError> {
        let start = self.begin_edit()?;
        let depth = owl_dl_core::nesting::nesting_depth(additions)
            .max(owl_dl_core::nesting::nesting_depth(removals));
        owl_dl_core::nesting::with_stack_for_depth(depth, || {
            self.commit(additions, removals, start)
        })
    }

    fn commit(
        &mut self,
        additions: &Onto,
        removals: &Onto,
        start: std::time::Instant,
    ) -> Result<Update, ReasonError> {
        let removed: Vec<_> = removals
            .iter()
            .filter_map(|a| self.source.take(a))
            .collect();
        let mut added = Vec::new();
        for a in additions {
            if !self.source.i().contains(a) {
                self.source.insert(a.clone());
                added.push(a);
            }
        }
        let deleted: Vec<_> = removed.iter().map(|a| &a.component).collect();
        let outcome = self.advance(&added, &deleted, start);
        if outcome.is_err() {
            for a in added {
                self.source.remove(a);
            }
            for a in removed {
                self.source.insert(a);
            }
        }
        #[cfg(test)]
        if self.check_fresh && outcome.is_ok() {
            self.assert_fresh();
        }
        outcome
    }

    fn begin_edit(&self) -> Result<std::time::Instant, ReasonError> {
        // Never allow a wrapped revision to match a stale client.
        self.revision()
            .checked_add(1)
            .ok_or(ReasonError::NoVerdict)?;
        Ok(std::time::Instant::now())
    }

    fn advance(
        &mut self,
        added: &[&horned_owl::model::AnnotatedComponent<RcStr>],
        deleted: &[&Comp],
        start: std::time::Instant,
    ) -> Result<Update, ReasonError> {
        // A role edit requires independent lowering on both sides. A full
        // conversion alone cannot justify reusing rows from a richer base.
        let mut adds_role = false;
        let supported = added.iter().all(|a| {
            let c = &a.component;
            if owl_dl_core::nesting::component_depth(c) > 128 {
                return false;
            }
            if allowed(c) {
                return true;
            }
            adds_role = true;
            independent(c)
        });
        // Only use a clean, independently lowered delta. On any uncertainty
        // ask the full converter for the authoritative diagnosis and errors.
        let delta = self
            .index
            .as_ref()
            .filter(|ix| supported && !ix.requires_full_conversion)
            .and_then(|_| {
                let mut batch = Onto::new();
                for a in added {
                    batch.insert((*a).clone());
                }
                convert_ontology(&batch)
                    .ok()
                    .filter(|o| eligible(o).is_ok())
            });
        let incremental = delta.is_some();
        let internal = match delta {
            Some(part) => part,
            None => convert_ontology(&self.source)?,
        };
        let reason = if !deleted.is_empty() && !incremental {
            Rebuild::Removal
        } else if let Err(reason) = eligible(&internal) {
            reason
        } else if !supported || (adds_role && !incremental) {
            Rebuild::Unsupported
        } else if let Some(index) = &mut self.index {
            let attempt = (|| {
                let mut change = index.retract(deleted)?;
                let first = index.len();
                for a in added {
                    index.add(&a.component);
                }
                index.finish_retraction(&mut change, first, &self.result)?;
                update_rows(
                    index,
                    &mut self.result,
                    first,
                    &internal,
                    incremental,
                    &change,
                )
            })();
            match attempt {
                Ok((update, mut diff)) => {
                    diff.batch_conversion = incremental;
                    #[cfg(test)]
                    if incremental {
                        self.delta_updates += 1;
                    }
                    if index.needs_compaction() {
                        diff.compacted = true;
                        // The rows are already committed. Drop the old symbol space
                        // before allocating a new one. If the optional index no
                        // longer fits, the next edit uses the no-clean-base path.
                        self.index = None;
                        self.index = build_index(&self.source, &self.result);
                    }
                    self.publish(update, diff, start);
                    return Ok(update);
                }
                Err(reason) => reason,
            }
        } else {
            Rebuild::NoCleanBase
        };
        // A failed fresh run must discard any provisional index extension.
        // The committed taxonomy is still valid; the next edit rebuilds.
        self.index = None;
        // Never classify just the batch when a locality guard declines reuse.
        let internal = if incremental {
            convert_ontology(&self.source)?
        } else {
            internal
        };
        let (next, index) = Self::fresh(&self.source, &internal)?;
        let diff = Changes::rebuilt(&self.result, &next);
        self.result = next;
        self.index = index;
        let update = Update::Fresh(reason);
        self.publish(update, diff, start);
        Ok(update)
    }
}

fn update_rows(
    index: &mut Index,
    result: &mut Classification,
    first: usize,
    internal: &InternalOntology,
    incremental: bool,
    change: &Retraction,
) -> Result<(Update, Changes), Rebuild> {
    let mut scratch = Scratch::default();
    if index.type_conflict() {
        return Err(Rebuild::EntityType);
    }
    let empty = index.extract(None, &mut scratch);
    if change.affected(index, first, &empty) {
        return Err(Rebuild::Global);
    }
    let reported = ReportedClasses::collect(internal);
    let old_len = result.classes.len();
    let new: Vec<_> = reported
        .iris
        .into_iter()
        .filter(|s| !result.index.contains_key(s))
        .collect();
    // The batch omits untouched classes. Append new names by IRI and
    // keep the old positions stable until retirement after the row checks.
    if !incremental && old_len + new.len() != reported.ids.len() {
        return Err(Rebuild::Module);
    }
    let mut affected: Vec<_> = index
        .signatures
        .iter()
        .enumerate()
        .filter_map(|(i, sig)| change.affected(index, first, sig).then_some(i))
        .collect();
    affected.extend(old_len..old_len + new.len());

    // Extract each new single-subject fixed point separately. Their union
    // suffices for every affected row and preserves the next edit's index.
    let mut module = Onto::new();
    let mut axioms = HashSet::new();
    let mut symbols = HashSet::new();
    let mut signatures = Vec::new();
    let build = Build::new_rc();
    let mut entries: usize = index.signatures.iter().map(Vec::len).sum();
    for &i in &affected {
        let name = if i < old_len {
            &result.classes[i]
        } else {
            &new[i - old_len]
        };
        let sig = index.extract(Some(name), &mut scratch);
        entries += sig.len();
        if i < old_len {
            entries -= index.signatures[i].len();
        }
        axioms.extend(scratch.axioms.iter().copied());
        if axioms.len() * 2 > index.len() || entries > MAX_ENTRIES {
            return Err(Rebuild::LargeModule);
        }
        symbols.extend(sig.iter().copied());
        signatures.push(sig);
        module.insert(Component::DeclareClass(DeclareClass(
            build.class(name.as_str()),
        )));
    }
    // Count surviving untouched subjects once, even when some retired
    // names also triggered module extraction. Capture IRIs before compaction.
    let mut diff = Changes {
        reused: old_len
            - change.gone.len()
            - affected
                .iter()
                .filter(|&&i| i < old_len && !change.gone.contains(&i))
                .count(),
        retired: change
            .gone
            .iter()
            .map(|&i| result.classes[i].clone())
            .collect(),
        added: new.clone(),
        ..Changes::default()
    };
    if affected.is_empty() {
        change.compact(index, result);
        return Ok((
            Update::Local {
                subjects: 0,
                axioms: 0,
            },
            diff,
        ));
    }
    index.include(&mut module, &axioms, &symbols);
    let part = crate::classify_step(&module).map_err(|_| Rebuild::Module)?;
    if !clean(&part) {
        return Err(Rebuild::Module);
    }
    let extra: HashMap<_, _> = new
        .iter()
        .enumerate()
        .map(|(i, n)| (n, i + old_len))
        .collect();
    let map: Vec<_> = part
        .classes
        .iter()
        .map(|name| {
            result
                .index
                .get(name)
                .or_else(|| extra.get(name))
                .copied()
                .ok_or(Rebuild::Module)
        })
        .collect::<Result<_, _>>()?;
    let EntailmentMatrix::Sparse(rows) = &mut result.entailed else {
        return Err(Rebuild::Module);
    };
    let mut changes = Vec::new();
    for (pos, &i) in map.iter().enumerate() {
        let unsat = part.unsatisfiable_idxs.contains(&pos);
        let mut row = Vec::new();
        if !unsat {
            for j in part.entailed.row_ascending(pos) {
                row.push(u32::try_from(map[j]).map_err(|_| Rebuild::Module)?);
            }
            row.sort_unstable();
        }
        let was_unsat = result.unsatisfiable_idxs.contains(&i);
        if affected.binary_search(&i).is_err() {
            // Incidental classes are never overwritten by partial rows.
            if was_unsat != unsat || rows[i] != row {
                return Err(Rebuild::Module);
            }
        } else {
            if !change.logical
                && i < old_len
                && !unsat
                && (was_unsat || rows[i].iter().any(|j| row.binary_search(j).is_err()))
            {
                return Err(Rebuild::Module);
            }
            if !change.gone.contains(&i) && (i >= old_len || was_unsat != unsat || rows[i] != row) {
                diff.changed.push(if i < old_len {
                    result.classes[i].clone()
                } else {
                    new[i - old_len].clone()
                });
            }
            changes.push((i, unsat, row));
        }
    }
    if changes.len() != affected.len() {
        return Err(Rebuild::Module);
    }

    // No fallible work after this point. Invalidate the transitive reduction
    // even if the change only introduced an equivalence or an empty class.
    for name in new {
        result.index.insert(name.clone(), result.classes.len());
        result.classes.push(name);
        rows.push(Vec::new());
        index.signatures.push(Vec::new());
    }
    for (i, sig) in affected.iter().zip(signatures) {
        index.signatures[*i] = sig;
    }
    for (i, unsat, row) in changes {
        rows[i] = row;
        if unsat {
            result.unsatisfiable_idxs.insert(i);
        } else {
            result.unsatisfiable_idxs.remove(&i);
        }
    }
    result.direct_index.take();
    result.stats = part.stats;
    change.compact(index, result);
    Ok((
        Update::Local {
            subjects: affected.len(),
            axioms: axioms.len(),
        },
        diff,
    ))
}

#[cfg(test)]
mod tests;
