//! What a wedge `Sat` says about individuals and their neighbours, for checks outside the
//! engine (the SWRL rules).

use owl_dl_core::ir::{ClassId, RoleId};

/// The completion graph of a `Sat` on an `ABox`-seeded engine, over its live nodes.
#[derive(Clone, Debug, Default)]
pub struct ModelView {
    /// The node of each individual, by individual id. Merged individuals share one.
    pub individuals: Vec<u32>,
    /// The classes of each node. A class that is not there does not hold in the model.
    pub labels: Vec<Vec<ClassId>>,
    /// Every edge, each once, as `role(from, to)`. Super-roles and compositions are not added.
    pub edges: Vec<(RoleId, u32, u32)>,
    /// For each node a representative, the same for nodes of which one may stand for the other
    /// (a blocked node continues as its blocker). The model unravels the graph: a role path of
    /// the model between two individuals is one of the graph with these nodes identified. The
    /// converse need not hold.
    pub folded: Vec<u32>,
}
