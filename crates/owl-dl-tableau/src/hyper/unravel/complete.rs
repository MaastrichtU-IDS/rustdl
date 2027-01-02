//! #892: make a `Sat` graph a model by adding labels ([`HyperEngine::judge_deep_bodies`]).
//!
//! A blocked node stands for a copy of its blocker, whose labels and subtree say more than its
//! own: `∃r.∃s.B ⊑ D` does not fire at a node whose `r`-child is blocked, though the copy has
//! the `s`-child with `B`. Expanding the blocked node gives `D`, but its children are blocked in
//! turn and hide the same one step further down, hundreds of times over on `galen`. Here the
//! clause is fired *through* the copy instead: the node gets `D`, and the ordinary search goes
//! on from there.
//!
//! Such a label is a guess. It rests on the blocker's labels, and the blocker can owe some of
//! them to its own surroundings. So nothing is concluded from a clash or a cut that follows: the
//! graph goes back to what it was, and it was not a model. After a `Sat` the whole unravelling is
//! checked again. If every clause holds in it, it is a model, no matter where the labels came
//! from, and a class that its root lacks is not implied. One that the root has may be a guess,
//! which is why `completed` keeps anything from reading labels as entailed.

use super::{Faults, UNRAVEL_STEP_BUDGET, ValidateIndex};
use smallvec::SmallVec;

use crate::hyper::{
    BlockExitVerdict, ClassId, DepSet, HNode, HyperEngine, HyperResult, OutOfTime, past,
};

/// How often labels are added and the graph checked again.
const MOST_ROUNDS: usize = 32;

/// The search between two checks may match clauses this many times as often as the search
/// before did in all, or as [`LEAST_MATCHES`] if that was less.
const MOST_MATCHES: u64 = 4;
const LEAST_MATCHES: u64 = 1_000;

/// What a check may take beyond [`UNRAVEL_STEP_BUDGET`]: with many individuals a graph has tens
/// of thousands of nodes.
const STEPS_PER_NODE: u64 = 1_000;

impl HyperEngine<'_> {
    /// Whether this engine judges its `Sat`s on the unravelling, because of a deep body.
    pub(in crate::hyper) fn judges_deep(&self, ix: &ValidateIndex) -> bool {
        self.judge_deep.is_some() && ix.not_star
    }

    /// Whether class `c` can be added to `n` as far as the labels of `n` tell.
    pub(super) fn has_room_for(&self, n: HNode, c: ClassId) -> bool {
        let node = &self.nodes[n.index()];
        node.is_excluded(c).is_none()
            && !(node.labels.iter()).any(|l| {
                let (l, c) = (l.index(), c.index());
                self.pair_disjoint(l.min(c), l.max(c))
            })
    }

    /// Check the whole unravelling of a top-level `Sat`'s graph, and complete the graph with
    /// labels where that makes it a model (see the module doc). Any verdict but `Validated`
    /// leaves the graph as it was.
    pub(in crate::hyper) fn judge_deep_bodies(
        &mut self,
        ix: &ValidateIndex,
        depth: usize,
    ) -> BlockExitVerdict {
        let unjudged = self.judge_deep == Some(OutOfTime::Unjudged);
        let mut given = None;
        let mut rounds = 0;
        let mut checked = None;
        let verdict = loop {
            let limit = UNRAVEL_STEP_BUDGET + STEPS_PER_NODE * self.nodes.len() as u64;
            let faults = match self.unravelling_faults(ix, limit) {
                Ok(faults) => faults,
                // A first walk found a failure, and that stands.
                Err(truncated) if given.is_some() && !(truncated && unjudged) => {
                    break BlockExitVerdict::Invalid;
                }
                Err(truncated) => break BlockExitVerdict::Unvalidatable { truncated },
            };
            if faults.is_empty() {
                break BlockExitVerdict::Validated;
            }
            // A round that changed nothing would repeat itself.
            let now = Some(self.graph_fingerprint());
            if faults.needs_more || rounds == MOST_ROUNDS || checked == now {
                break BlockExitVerdict::Invalid;
            }
            checked = now;
            rounds += 1;
            if given.is_none() {
                let skipped = (self.blocked_gen.clone(), self.blocked_gen_mark.clone());
                given = Some((self.save(), skipped));
            }
            if !self.go_on_with(faults, depth) {
                if unjudged && past(self.deadline) {
                    break BlockExitVerdict::Unvalidatable { truncated: true };
                }
                break BlockExitVerdict::Invalid;
            }
        };
        if let Some((graph, skipped)) = given {
            if verdict == BlockExitVerdict::Validated {
                self.completed = true;
                crate::note_wedge_model_completed();
            } else {
                self.restore(graph);
                (self.blocked_gen, self.blocked_gen_mark) = skipped;
                self.worklist.clear();
            }
        }
        verdict
    }

    /// Add what `faults` asks for and search on. `false`: this ended without a graph to check.
    fn go_on_with(&mut self, faults: Faults, depth: usize) -> bool {
        let skipped = !faults.open.is_empty();
        for (n, c) in faults.labels {
            self.add_label(n, c, DepSet::EMPTY);
        }
        for (n, head) in faults.open {
            self.apply_head_atom(head, n, &SmallVec::new(), DepSet::EMPTY);
        }
        let most = self.most_matches;
        let so_far = self.stats.match_attempts;
        let more = so_far.max(LEAST_MATCHES).saturating_mul(MOST_MATCHES);
        self.most_matches = most.min(so_far.saturating_add(more));
        // The #137 net, a replay of the whole graph, looks for successors that were skipped at a
        // node blocked then and not now. The check finds these too, as `open`, and mostly there
        // are none. Where there are, the net gets them all at once.
        let net = (self.reseed_verify, self.reseed_at_leaf);
        if !skipped {
            (self.reseed_verify, self.reseed_at_leaf) = (false, false);
        }
        // As an inner search: its `Sat` is not checked here but by the caller.
        self.solve_nesting += 1;
        let answer = self.solve(depth);
        self.solve_nesting -= 1;
        (self.reseed_verify, self.reseed_at_leaf) = net;
        self.most_matches = most;
        answer == HyperResult::Sat && !self.stopped_by_a_backstop()
    }
}
