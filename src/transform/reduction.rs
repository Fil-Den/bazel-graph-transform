use petgraph::{
    algo::toposort,
    visit::{EdgeRef as _, NodeIndexable},
};

use crate::{BazelGraph, EdgeKind, Error};

pub(super) fn reduce(graph: &mut BazelGraph) -> Result<(), Error> {
    if graph
        .inner
        .edge_weights()
        .any(|edge| edge.kind != EdgeKind::Dependency)
    {
        return Err(Error::UnsupportedReductionEdges);
    }
    let order = toposort(&graph.inner, None).map_err(|_| Error::CyclicGraph)?;
    let mut ranks = vec![0; graph.inner.node_bound()];
    for (rank, node) in order.iter().enumerate() {
        ranks[node.index()] = rank;
    }

    // Visit each source's direct dependencies in topological order. Only an
    // earlier dependency can reach a later one, and any path to a candidate is
    // confined to ranks at or below that candidate.
    let mut visited = vec![0; ranks.len()];
    let mut outgoing = Vec::new();
    let mut stack = Vec::new();
    let mut redundant = Vec::new();
    for (rank, source) in order.into_iter().enumerate() {
        outgoing.extend(
            graph
                .inner
                .edges(source)
                .map(|edge| (edge.target(), edge.id())),
        );
        if outgoing.len() > 1 {
            outgoing.sort_unstable_by_key(|(node, _)| ranks[node.index()]);
            let limit = ranks[outgoing[outgoing.len() - 1].0.index()];
            let visit = rank + 1;
            for &(target, edge) in &outgoing {
                if visited[target.index()] == visit {
                    redundant.push(edge);
                    continue;
                }
                if ranks[target.index()] == limit {
                    continue;
                }
                stack.push(target);
                while let Some(node) = stack.pop() {
                    for neighbor in graph.inner.neighbors(node) {
                        if ranks[neighbor.index()] <= limit && visited[neighbor.index()] != visit {
                            visited[neighbor.index()] = visit;
                            if ranks[neighbor.index()] < limit {
                                stack.push(neighbor);
                            }
                        }
                    }
                }
            }
        }
        outgoing.clear();
    }
    for edge in redundant {
        graph.inner.remove_edge(edge);
    }
    Ok(())
}
