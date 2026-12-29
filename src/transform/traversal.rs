use std::collections::VecDeque;

use petgraph::{visit::NodeIndexable, Direction as GraphDirection};

use crate::{BazelGraph, Error};

use super::Direction;

pub(super) fn retain_reachable(
    graph: &mut BazelGraph,
    root: &str,
    depth: usize,
    direction: Direction,
) -> Result<(), Error> {
    let root = graph
        .index(root)
        .ok_or_else(|| Error::UnknownRoot(root.to_owned()))?;
    let direction = match direction {
        Direction::Dependencies => GraphDirection::Outgoing,
        Direction::Dependents => GraphDirection::Incoming,
    };

    let mut visited = vec![false; graph.inner.node_bound()];
    visited[root.index()] = true;
    let mut queue = VecDeque::from([(root, 0)]);
    while let Some((node, distance)) = queue.pop_front() {
        if distance == depth {
            continue;
        }
        for neighbor in graph.inner.neighbors_directed(node, direction) {
            if !visited[neighbor.index()] {
                visited[neighbor.index()] = true;
                queue.push_back((neighbor, distance + 1));
            }
        }
    }

    graph.retain_indices(|index, _| visited[index.index()]);
    Ok(())
}
