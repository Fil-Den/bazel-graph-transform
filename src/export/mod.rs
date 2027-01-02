mod cosmograph;
mod cx2;

use petgraph::visit::{EdgeRef as _, IntoEdgeReferences, NodeIndexable};
use serde::{Serialize, Serializer};

use crate::{graph::Index, BazelGraph, Edge};

pub use cosmograph::CosmographOptions;
pub use cx2::Cx2Options;

impl BazelGraph {
    /// Assign dense IDs in label order and sort edges by those IDs and kind.
    fn ordered_graph(&self) -> (Vec<Index>, Vec<EdgeEntry>) {
        let mut nodes: Vec<_> = self.inner.node_indices().collect();
        nodes.sort_unstable_by(|&a, &b| self.inner[a].label.cmp(&self.inner[b].label));

        let mut ids = vec![0; self.inner.node_bound()];
        for (id, index) in nodes.iter().enumerate() {
            ids[index.index()] = id;
        }
        let mut edges: Vec<_> = self
            .inner
            .edge_references()
            .map(|edge| EdgeEntry {
                s: ids[edge.source().index()],
                t: ids[edge.target().index()],
                edge: *edge.weight(),
            })
            .collect();
        edges.sort_unstable_by_key(|edge| (edge.s, edge.t, edge.edge.kind));

        (nodes, edges)
    }
}

struct MemberSample<'a>(&'a [std::sync::Arc<str>]);

impl Serialize for MemberSample<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|label| label.as_ref()))
    }
}

struct EdgeEntry {
    s: usize,
    t: usize,
    edge: Edge,
}
