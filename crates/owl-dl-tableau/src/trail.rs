//! Log-and-undo trail for tableau backtracking.
//!
//! Every mutation of the [`crate::CompletionGraph`] that happens after
//! a [`Checkpoint`] entry must push a matching [`TrailEntry`] so that
//! [`TableauTrail::rollback_to`] can restore the graph to the
//! checkpointed state.
//!
//! [`Checkpoint`]: TrailEntry::Checkpoint
//!
//! ## Why a single trail (not per-node snapshots)
//!
//! ALC tableau backtracking visits exponentially many branches in the
//! worst case. Snapshotting the entire graph at every ⊔ choice point
//! is O(graph) per branch — fatal. A flat trail records O(1)
//! information per mutation and rolls back by replaying entries in
//! reverse; cost is proportional to *changes since the checkpoint*,
//! not graph size.
//!
//! ## Why `Checkpoint` is just a marker
//!
//! A checkpoint records a position in the trail and the node count at
//! that position. `rollback_to(cp)` truncates the trail back to that
//! position, undoing every later entry in reverse order. The
//! [`TrailEntry::NodeCreated`] variant carries no payload because
//! "the node count before this entry" is reconstructible from the
//! position of the entry in the trail — but we store the *prior* node
//! count anyway so rollback doesn't have to count.

use crate::graph::{CompletionGraph, NodeId};
use owl_dl_core::{ConceptId, IndividualId, Role, RoleId};

/// A single recorded mutation of the completion graph, or a checkpoint
/// marker.
///
/// Entries are appended in the order the mutations happen and undone
/// in reverse order on rollback.
#[derive(Clone, Debug)]
pub enum TrailEntry {
    /// `c` was added to `node`'s label list. Undo: remove it.
    LabelAdded { node: NodeId, concept: ConceptId },
    /// `(role, target)` was appended to `from`'s edge list. Undo: pop
    /// the last edge from `from`. Edges are append-only between
    /// checkpoints, so the last entry is the right one.
    EdgeAdded {
        from: NodeId,
        role: RoleId,
        target: NodeId,
    },
    /// A new node was allocated. `prior_len` is the node-arena length
    /// *before* this allocation; rollback truncates back to that
    /// length, dropping this node and any nodes created after it.
    NodeCreated { prior_len: usize },
    /// `a` and `b` were marked pairwise distinct. Undo removes the
    /// last entry on each node's `inequalities` list (append-only
    /// discipline between checkpoints lets us pop without scanning),
    /// with its `inequality_deps` entry.
    DistinctMarked { a: NodeId, b: NodeId },
    /// An out-edge `(role, target)` was removed from `from`'s edge
    /// list at position `position`. The mirror in-edge at `target`
    /// was also removed; both halves are restored on undo. Used by
    /// `merge_into` to re-anchor edges to the merge target.
    ///
    /// `prior_edge_deps` and `prior_in_edge_deps` carry the
    /// [`crate::DepSet`]s that were attached to those edge slots
    /// before removal, so undo can re-insert them in lockstep with
    /// the edges themselves. Phase 4 commit 1 invariant.
    EdgeRemoved {
        from: NodeId,
        role: RoleId,
        target: NodeId,
        position: usize,
        in_position: usize,
        prior_edge_deps: crate::graph::DepSet,
        prior_in_edge_deps: crate::graph::DepSet,
    },
    /// `node` was marked as merged into `new_target`. Undo restores
    /// the prior `merged_into` value (usually `None`).
    MergedRedirect {
        node: NodeId,
        new_target: NodeId,
        prior_redirect: Option<NodeId>,
    },
    /// `node` was pruned (#362); undo puts it back. Its edges come back through
    /// their own `EdgeRemoved` entries.
    Pruned { node: NodeId },
    /// `node`'s `parent` / `parent_role` was rewritten (typically
    /// during merge, when a child's parent was the source side and
    /// needs to point at the target). Undo restores the prior
    /// `(parent, parent_role)` pair.
    ParentRewritten {
        node: NodeId,
        prior_parent: Option<NodeId>,
        prior_parent_role: Option<Role>,
    },
    /// The canonical node for `individual` (the `O` axis of `SROIQ`)
    /// was changed. Stored on the [`crate::TableauContext`], outside
    /// the graph itself; the trail entry holds the prior mapping so
    /// undo restores it.
    NominalAssigned {
        individual: IndividualId,
        prior: Option<NodeId>,
    },
    /// Marker recording a position in the trail. [`TableauTrail::rollback_to`]
    /// takes the [`Checkpoint`] returned by [`TableauTrail::checkpoint`]
    /// and undoes everything after it.
    Checkpoint,
    /// `saturate` reached a fixpoint here (#288). Not a mutation; undo is a
    /// no-op. `pending` lists the nodes a full pass would visit again on the
    /// next call. See [`TableauTrail::labels_since_stable`].
    StableMark { pending: Vec<NodeId> },
}

/// Opaque handle into the trail returned by [`TableauTrail::checkpoint`].
///
/// Pass back to [`TableauTrail::rollback_to`] to restore the graph to
/// the state it had when the checkpoint was created.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    /// Index of the [`TrailEntry::Checkpoint`] entry in the trail.
    position: usize,
}

/// Append-only log of [`TrailEntry`]s, plus rollback.
///
/// The trail does not own the graph; rollback takes a `&mut CompletionGraph`
/// and applies the inverse of each entry in reverse order.
#[derive(Clone, Debug, Default)]
pub struct TableauTrail {
    entries: Vec<TrailEntry>,
    /// Bumped on every record, checkpoint and rollback, so it changes whenever
    /// the graph may have. Unlike `len`, it never repeats after a rollback, which
    /// makes it a sound cache key for derived state (#288).
    generation: u64,
    /// #563: like `generation`, but not bumped by a checkpoint, a
    /// [`TrailEntry::StableMark`], or a label the caller records with
    /// [`Self::record_quiet_label`]: the key of the NN-cascade memo, whose answers
    /// read only edges, parents, redirects and a few kinds of label.
    nn_generation: u64,
    /// #664: the smallest node index any entry recorded or undone since the last
    /// [`Self::take_touched_floor`] touched (`usize::MAX`: none). A pair-blocking
    /// verdict for node `n` reads only nodes `≤ n` while tree parents precede their
    /// children, so verdicts below the floor survive the generation. Starts at 0
    /// (everything touched), the safe value for a fresh or replaced trail.
    touched_floor: std::cell::Cell<usize>,
    /// #664: some `ParentRewritten` was recorded. A rewritten parent need not precede
    /// its child, so the floor no longer bounds what a verdict reads. Sticky.
    reparented: bool,
}

/// #664: the smallest node index `entry` touches, for [`TableauTrail::take_touched_floor`].
/// A re-parent or a nominal reassignment counts as touching everything.
fn entry_floor(entry: &TrailEntry) -> usize {
    let i = |n: &NodeId| n.index() as usize;
    match entry {
        TrailEntry::LabelAdded { node, .. } | TrailEntry::Pruned { node } => i(node),
        TrailEntry::EdgeAdded { from, target, .. }
        | TrailEntry::EdgeRemoved { from, target, .. } => i(from).min(i(target)),
        TrailEntry::NodeCreated { prior_len } => *prior_len,
        TrailEntry::DistinctMarked { a, b } => i(a).min(i(b)),
        TrailEntry::MergedRedirect {
            node,
            new_target,
            prior_redirect,
        } => i(node)
            .min(i(new_target))
            .min(prior_redirect.as_ref().map_or(usize::MAX, i)),
        TrailEntry::ParentRewritten { .. } | TrailEntry::NominalAssigned { .. } => 0,
        TrailEntry::Checkpoint | TrailEntry::StableMark { .. } => usize::MAX,
    }
}

impl TableauTrail {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Record a checkpoint. The returned handle is the only legal
    /// argument to [`Self::rollback_to`].
    pub fn checkpoint(&mut self) -> Checkpoint {
        self.generation += 1;
        let position = self.entries.len();
        self.entries.push(TrailEntry::Checkpoint);
        Checkpoint { position }
    }

    pub(crate) fn record(&mut self, entry: TrailEntry) {
        self.generation += 1;
        self.note_touched(&entry);
        if !matches!(entry, TrailEntry::StableMark { .. }) {
            self.nn_generation += 1;
        }
        self.entries.push(entry);
    }

    /// [`Self::record`] for a [`TrailEntry::LabelAdded`] whose concept the caller
    /// knows no NN-cascade answer reads (#563): bumps `generation` only.
    pub(crate) fn record_quiet_label(&mut self, node: NodeId, concept: ConceptId) {
        self.generation += 1;
        let entry = TrailEntry::LabelAdded { node, concept };
        self.note_touched(&entry);
        self.entries.push(entry);
    }

    fn note_touched(&mut self, entry: &TrailEntry) {
        if matches!(entry, TrailEntry::ParentRewritten { .. }) {
            self.reparented = true;
        }
        let f = entry_floor(entry);
        if f < self.touched_floor.get() {
            self.touched_floor.set(f);
        }
    }

    /// #664: the smallest node index touched since the last call (`usize::MAX`:
    /// none), and reset. One consumer: the pair-blocking verdict memo.
    pub(crate) fn take_touched_floor(&self) -> usize {
        self.touched_floor.replace(usize::MAX)
    }

    /// #664: whether a `ParentRewritten` was ever recorded on this trail.
    pub(crate) fn reparented(&self) -> bool {
        self.reparented
    }

    /// If the graph is a saturation fixpoint plus local label additions only,
    /// the labelled nodes and the last [`TrailEntry::StableMark`]'s deferred
    /// set: scanning back from the end meets nothing but local
    /// [`TrailEntry::LabelAdded`]s and [`TrailEntry::Checkpoint`]s before a
    /// mark. A rollback pops entries, so after one the scan sees the restored
    /// state. `local(c)` must say whether a label `c` only matters to its own
    /// node and that node's neighbours; any other label also disqualifies.
    #[must_use]
    pub fn labels_since_stable(
        &self,
        local: impl Fn(ConceptId) -> bool,
    ) -> Option<(Vec<NodeId>, &[NodeId])> {
        let mut labelled = Vec::new();
        for entry in self.entries.iter().rev() {
            match entry {
                TrailEntry::StableMark { pending } => return Some((labelled, pending)),
                TrailEntry::LabelAdded { node, concept } if local(*concept) => {
                    labelled.push(*node);
                }
                TrailEntry::Checkpoint => {}
                _ => return None,
            }
        }
        None
    }

    /// Whether any entry past `len` mutates the graph: a
    /// [`TrailEntry::StableMark`] records a fixpoint, not a change (#288).
    #[must_use]
    pub fn mutated_since(&self, len: usize) -> bool {
        self.entries[len.min(self.entries.len())..]
            .iter()
            .any(|e| !matches!(e, TrailEntry::StableMark { .. }))
    }

    /// Whether the entries past `len` add at least one label and otherwise only
    /// edges, inequalities, checkpoints and stable marks: no node was created,
    /// merged, pruned or re-parented (#562). `false` if the trail is shorter than
    /// `len`.
    #[must_use]
    pub fn grew_labels_only_since(&self, len: usize) -> bool {
        let Some(tail) = self.entries.get(len..) else {
            return false;
        };
        let mut label = false;
        for e in tail {
            match e {
                TrailEntry::LabelAdded { .. } => label = true,
                TrailEntry::EdgeAdded { .. }
                | TrailEntry::DistinctMarked { .. }
                | TrailEntry::Checkpoint
                | TrailEntry::StableMark { .. } => {}
                _ => return false,
            }
        }
        label
    }

    /// A counter that changes whenever the trail does; see `generation`.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// A counter that changes whenever the trail records anything but a
    /// checkpoint, a stable mark or a quiet label, and on every rollback (#563).
    #[must_use]
    pub fn nn_generation(&self) -> u64 {
        self.nn_generation
    }

    /// Undo every entry after `cp` in reverse order and drop the
    /// checkpoint itself. The graph is restored bit-for-bit to its
    /// state at the moment [`Self::checkpoint`] returned.
    ///
    /// # Panics
    ///
    /// Panics if `cp` does not point at a [`TrailEntry::Checkpoint`]
    /// — for example if the trail was already rolled back past it.
    pub fn rollback_to(&mut self, cp: Checkpoint, graph: &mut CompletionGraph) {
        assert!(
            cp.position < self.entries.len(),
            "checkpoint already rolled back"
        );
        assert!(
            matches!(self.entries[cp.position], TrailEntry::Checkpoint),
            "checkpoint handle does not point at a Checkpoint entry"
        );
        self.generation += 1;
        self.nn_generation += 1;
        // #491: a `LabelAdded` undo leaves the node's `label_sig` stale; it is
        // recomputed once per touched node after the loop, not once per undone
        // label. Per entry, a rollback of K labels on a node holding L labels cost
        // K·L hashes (minutes on `ore_ont_7581`, where one node holds ~330k labels
        // and a deadline-cut search unwinds hundreds of frames). Nothing reads
        // `label_sig` between undos (`undo` has no other caller and no arm reads
        // it), so the result is bit-identical to the per-entry recompute.
        let mut touched: smallvec::SmallVec<[NodeId; 8]> = smallvec::SmallVec::new();
        while self.entries.len() > cp.position {
            let entry = self.entries.pop().expect("non-empty by loop guard");
            self.note_touched(&entry);
            if let TrailEntry::LabelAdded { node, .. } = entry
                && touched.last() != Some(&node)
            {
                touched.push(node);
            }
            undo(&entry, graph);
        }
        touched.sort_unstable();
        touched.dedup();
        for node in touched {
            // A node created after the checkpoint was truncated by its own
            // `NodeCreated` undo (popped after its labels'); it is gone, and its
            // index is past the arena. Truncation only shortens the tail and no
            // node is allocated during a rollback, so an index below the length
            // is still the node that was touched.
            if (node.index() as usize) < graph.len() {
                let sig = crate::graph::label_sig_of(&graph.node(node).labels);
                let hash = crate::graph::label_hash_of(&graph.node(node).labels);
                let b = graph.blocking_mut(node);
                b.label_sig = sig;
                b.label_hash = hash;
            }
        }
    }
}

#[allow(clippy::too_many_lines)]
fn undo(entry: &TrailEntry, graph: &mut CompletionGraph) {
    match *entry {
        TrailEntry::LabelAdded { node, concept } => {
            let n = graph.node_mut(node);
            let pos = n
                .labels
                .binary_search(&concept)
                .expect("LabelAdded undo: concept missing from sorted labels");
            n.labels.remove(pos);
            // The parallel `label_deps` always tracks `labels` in
            // lockstep — `add_label_with_deps` pushes both, undo pops
            // both. Phase 4 commit 1 invariant: every `LabelAdded`
            // entry corresponds to one push on each.
            debug_assert!(
                pos < n.label_deps.len(),
                "LabelAdded undo: label_deps shorter than labels"
            );
            n.label_deps.remove(pos);
            // `label_sig` (the OR of `label_sig_bit` over `labels`) is now stale:
            // removing a concept may or may not clear its bit. `rollback_to`
            // recomputes it once per touched node when the loop ends (#491).
            // Conservatively clear the residual-saturation memo:
            // any label removal might have removed a residual. The
            // next `apply_residual_gcis` call will re-materialize
            // (binary-search-confirmed no-op for residuals still
            // present, real insert for the one(s) just rolled back).
            graph.set_residuals_saturated(node, false);
        }
        TrailEntry::EdgeAdded { from, role, target } => {
            // Pop the outgoing edge at `from`.
            let from_node = graph.node_mut(from);
            let last = from_node
                .edges
                .pop()
                .expect("EdgeAdded undo: edge list empty");
            debug_assert_eq!(
                last,
                (role, target),
                "EdgeAdded undo: trail/graph edge mismatch"
            );
            // Same append-only discipline for `edge_deps`. Always
            // pushed in lockstep with `edges`; same length invariant.
            from_node
                .edge_deps
                .pop()
                .expect("EdgeAdded undo: edge_deps empty");
            // Pop the mirror in-edge at `target` plus its dep
            // mirror. Every EdgeAdded entry on the trail corresponds
            // to one push on each side.
            let target_node = graph.node_mut(target);
            let last_in = target_node
                .in_edges
                .pop()
                .expect("EdgeAdded undo: target in-edges empty");
            debug_assert_eq!(
                last_in,
                (role, from),
                "EdgeAdded undo: trail/graph in-edge mismatch"
            );
            target_node
                .in_edge_deps
                .pop()
                .expect("EdgeAdded undo: target in_edge_deps empty");
        }
        TrailEntry::NodeCreated { prior_len } => {
            graph.truncate_nodes(prior_len);
        }
        TrailEntry::DistinctMarked { a, b } => {
            // Pop the trailing peer from each side; the mark is
            // symmetric and append-only between checkpoints.
            let ineq_a = &mut graph.node_mut(a).inequalities;
            let last = ineq_a.pop().expect("DistinctMarked undo: a empty");
            debug_assert_eq!(last, b, "DistinctMarked undo: a/b mismatch");
            graph
                .node_mut(a)
                .inequality_deps
                .pop()
                .expect("DistinctMarked undo: a deps empty");
            let ineq_b = &mut graph.node_mut(b).inequalities;
            let last = ineq_b.pop().expect("DistinctMarked undo: b empty");
            debug_assert_eq!(last, a, "DistinctMarked undo: b/a mismatch");
            graph
                .node_mut(b)
                .inequality_deps
                .pop()
                .expect("DistinctMarked undo: b deps empty");
            for n in [a, b] {
                debug_assert_eq!(
                    graph.node(n).inequalities.len(),
                    graph.node(n).inequality_deps.len()
                );
            }
        }
        TrailEntry::EdgeRemoved {
            from,
            role,
            target,
            position,
            in_position,
            ref prior_edge_deps,
            ref prior_in_edge_deps,
        } => {
            // Re-insert the out-edge at the original position.
            let from_node = graph.node_mut(from);
            from_node.edges.insert(position, (role, target));
            from_node
                .edge_deps
                .insert(position, prior_edge_deps.clone());
            // Re-insert the mirror in-edge.
            let target_node = graph.node_mut(target);
            target_node.in_edges.insert(in_position, (role, from));
            target_node
                .in_edge_deps
                .insert(in_position, prior_in_edge_deps.clone());
        }
        TrailEntry::MergedRedirect {
            node,
            new_target: _,
            prior_redirect,
        } => {
            graph.node_mut(node).merged_into = prior_redirect;
        }
        TrailEntry::Pruned { node } => {
            graph.node_mut(node).pruned = false;
        }
        TrailEntry::ParentRewritten {
            node,
            prior_parent,
            prior_parent_role,
        } => {
            let n = graph.node_mut(node);
            n.parent = prior_parent;
            n.parent_role = prior_parent_role;
            // Mirror into the cache-dense blocking summary.
            let b = graph.blocking_mut(node);
            b.parent = prior_parent;
            b.parent_role = prior_parent_role;
        }
        TrailEntry::NominalAssigned { individual, prior } => match prior {
            Some(node) => {
                graph.nominals.insert(individual, node);
            }
            None => {
                graph.nominals.remove(&individual);
            }
        },
        TrailEntry::Checkpoint | TrailEntry::StableMark { .. } => {}
    }
}
