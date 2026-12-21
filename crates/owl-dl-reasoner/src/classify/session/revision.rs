//! Whole snapshot comparison and removal-specific row maintenance.
use super::{
    Classification, Comp, Component, ElSession, EntailmentMatrix, HashSet, Index, Onto,
    ReasonError, Update,
};

fn metadata(c: &Comp) -> bool {
    matches!(
        c,
        Component::AnnotationAssertion(_)
            | Component::OntologyAnnotation(_)
            | Component::OntologyID(_)
            | Component::DocIRI(_)
    )
}

impl ElSession {
    /// Replace the resolved import closure with a complete snapshot.
    /// Only reasoning components and declarations need exact comparison.
    /// The new source retains all metadata for subsequent exact edits.
    ///
    /// # Errors
    /// Conversion or classification failure keeps the last committed source
    /// and answers. A subsequent edit may need to rebuild the index.
    pub fn replace(&mut self, next: Onto) -> Result<Update, ReasonError> {
        let start = self.begin_edit()?;
        let depth = owl_dl_core::nesting::nesting_depth(&next)
            .max(owl_dl_core::nesting::nesting_depth(&self.source));
        owl_dl_core::nesting::with_stack_for_depth(depth, || {
            let mut additions = Vec::new();
            for a in &next {
                if metadata(&a.component) {
                    // Skipping metadata identity comparisons must not hide
                    // a new annotation property colliding with an old class.
                    if let Some(ix) = &mut self.index {
                        ix.add(&a.component);
                    }
                } else if !self.source.i().contains(a) {
                    additions.push(a.clone());
                }
            }
            let old = std::mem::replace(&mut self.source, next);
            let deleted: Vec<_> = old
                .iter()
                .filter(|a| !metadata(&a.component) && !self.source.i().contains(a))
                .map(|a| &a.component)
                .collect();
            let added: Vec<_> = additions.iter().collect();
            let outcome = self.advance(&added, &deleted, start);
            if outcome.is_err() {
                self.source = old;
                self.index = None;
            }
            #[cfg(test)]
            if self.check_fresh && outcome.is_ok() {
                self.assert_fresh();
            }
            outcome
        })
    }
}

#[derive(Default)]
pub(super) struct Retraction {
    pub(super) logical: bool,
    // A deleted rule fires if any one term was fully present. Keep the
    // singletons in dirty and the remaining conjunctions intact.
    pub(super) conjunctions: Vec<Vec<usize>>,
    pub(super) dirty: Vec<bool>,
    pub(super) candidates: HashSet<usize>,
    pub(super) gone: HashSet<usize>,
    pub(super) skip: usize,
}

impl Retraction {
    // Test the old fixed point. Any first difference in extraction must
    // either lose a previously fired rule or fire an added one.
    pub(super) fn affected(&self, index: &Index, first: usize, sig: &[usize]) -> bool {
        (self.logical && sig.iter().any(|&s| self.dirty[s]))
            || self
                .conjunctions
                .iter()
                .any(|term| term.iter().all(|sym| sig.binary_search(sym).is_ok()))
            || index.affected(first + self.skip, sig)
    }

    pub(super) fn compact(&self, index: &mut Index, result: &mut Classification) {
        if self.gone.is_empty() {
            return;
        }
        let mut next = 0;
        let map: Vec<_> = (0..result.classes.len())
            .map(|i| {
                if self.gone.contains(&i) {
                    None
                } else {
                    let pos = next;
                    next += 1;
                    Some(pos)
                }
            })
            .collect();
        fn keep<T>(items: &mut Vec<T>, map: &[Option<usize>]) {
            let mut positions = map.iter();
            items.retain(|_| positions.next().is_some_and(Option::is_some));
        }
        let EntailmentMatrix::Sparse(rows) = &mut result.entailed else {
            unreachable!("indexed session uses sparse rows")
        };
        keep(rows, &map);
        keep(&mut index.signatures, &map);
        keep(&mut result.classes, &map);
        for row in rows {
            row.retain_mut(|j| {
                if let Some(pos) = map[*j as usize] {
                    *j = u32::try_from(pos).expect("position only decreases");
                    true
                } else {
                    false
                }
            });
        }
        result.unsatisfiable_idxs = result
            .unsatisfiable_idxs
            .iter()
            .filter_map(|&i| map[i])
            .collect();
        result.index = result
            .classes
            .iter()
            .enumerate()
            .map(|(i, name)| (name.clone(), i))
            .collect();
        result.direct_index.take();
    }
}
