//! [`HyperEngine::model_view`].

use super::super::{HNode, HyperEngine, subset_sorted};
use crate::model_view::ModelView;
use owl_dl_core::ir::RoleId;
use std::collections::{BTreeSet, HashMap};

/// Pairs of nodes compared before all nodes without a name are identified instead.
const FOLD_BUDGET: usize = 20_000_000;

fn find(rep: &mut [u32], mut x: u32) -> u32 {
    while rep[x as usize] != x {
        rep[x as usize] = rep[rep[x as usize] as usize];
        x = rep[x as usize];
    }
    x
}

impl HyperEngine<'_> {
    /// The graph of a seeded engine after `Sat`. `None` if an individual has no live node.
    #[must_use]
    pub fn model_view(&self, individuals: u32) -> Option<ModelView> {
        let nodes = || (0..self.nodes.len()).map(|i| HNode(u32::try_from(i).expect("fits u32")));
        let mut number: Vec<Option<u32>> = vec![None; self.nodes.len()];
        let mut labels = Vec::new();
        for n in nodes().filter(|&n| self.is_live(n)) {
            number[n.index()] = Some(u32::try_from(labels.len()).expect("fits u32"));
            labels.push(self.nodes[n.index()].labels.clone());
        }
        let live = |n: HNode| number[self.resolve_ro(n).index()];
        let mut edges = BTreeSet::new();
        for n in nodes() {
            let Some(at) = number[n.index()] else {
                continue;
            };
            for &(role, to) in &self.nodes[n.index()].edges {
                if let Some(to) = live(to) {
                    let (from, to) = if role.is_inverse() {
                        (to, at)
                    } else {
                        (at, to)
                    };
                    edges.insert((role.role_id(), from, to));
                }
            }
        }
        debug_assert!(
            self.back_edges_are_edges(&live, &edges),
            "an edge known at its end alone"
        );
        if individuals as usize > self.nodes.len() {
            return None;
        }
        let of: Vec<u32> = (0..individuals)
            .map(|i| live(HNode(i)))
            .collect::<Option<_>>()?;
        let folded = self.folded(&of, labels.len(), &live);
        Some(ModelView {
            individuals: of,
            labels,
            edges: edges.into_iter().collect(),
            folded,
        })
    }

    /// Whether `edges` has every entry of a live node's `preds`. The engine writes the forward
    /// half of an edge wherever it writes the backward one, a merge copies the forward halves of
    /// the node that goes, links into it are read through its representative, and a prune
    /// takes both halves: the forward halves of the live nodes are all there is.
    fn back_edges_are_edges(
        &self,
        live: &impl Fn(HNode) -> Option<u32>,
        edges: &BTreeSet<(RoleId, u32, u32)>,
    ) -> bool {
        (0..self.nodes.len()).all(|i| {
            let n = HNode(u32::try_from(i).expect("fits u32"));
            let Some(at) = live(n).filter(|_| self.is_live(n)) else {
                return true;
            };
            self.nodes[i].preds.iter().all(|&(role, from)| {
                live(from).is_none_or(|from| {
                    let (from, to) = if role.is_inverse() {
                        (at, from)
                    } else {
                        (from, at)
                    };
                    edges.contains(&(role.role_id(), from, to))
                })
            })
        })
    }

    /// Identify each node with every node that could block it: created earlier, entered by the
    /// same role, with all its labels. That is implied by every blocking test of the engine
    /// (which asks for more), under pair blocking.
    fn folded(
        &self,
        named: &[u32],
        count: usize,
        live: &impl Fn(HNode) -> Option<u32>,
    ) -> Vec<u32> {
        let mut rep: Vec<u32> = (0..u32::try_from(count).expect("fits u32")).collect();
        let mut buckets: HashMap<_, Vec<HNode>> = HashMap::new();
        for i in 0..self.nodes.len() {
            let node = &self.nodes[i];
            if let (Some(_), Some(role)) = (node.parent, node.parent_role) {
                let n = HNode(u32::try_from(i).expect("fits u32"));
                buckets.entry(role).or_default().push(n);
            }
        }
        let cost: usize = buckets
            .values()
            .map(|b| b.len().saturating_mul(b.len()))
            .sum();
        if !self.double_blocking || cost > FOLD_BUDGET {
            let named: BTreeSet<u32> = named.iter().copied().collect();
            let hub = (0..).zip(&rep).map(|(i, _)| i).find(|i| !named.contains(i));
            if let Some(hub) = hub {
                for r in rep.iter_mut().filter(|r| !named.contains(r)) {
                    *r = hub;
                }
            }
            return rep;
        }
        for bucket in buckets.values() {
            for &n in bucket {
                let Some(at) = live(n).filter(|_| self.is_live(n)) else {
                    continue;
                };
                let node = &self.nodes[n.index()];
                for &m in bucket {
                    let other = &self.nodes[m.index()];
                    if other.order < node.order
                        && node.label_sig & !other.label_sig == 0
                        && subset_sorted(&node.labels, &other.labels)
                        && let Some(to) = live(m)
                    {
                        let (a, b) = (find(&mut rep, at), find(&mut rep, to));
                        rep[a.max(b) as usize] = a.min(b);
                    }
                }
            }
        }
        for i in 0..rep.len() {
            rep[i] = find(&mut rep, u32::try_from(i).expect("fits u32"));
        }
        rep
    }
}
