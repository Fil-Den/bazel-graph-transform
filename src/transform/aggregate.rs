use std::{collections::HashMap, sync::Arc};

use petgraph::visit::{EdgeRef as _, IntoEdgeReferences, NodeIndexable};

use crate::{graph::Index, Aggregate, BazelGraph, Edge, Error, Node, NodeKind};

const MEMBER_SAMPLE_LIMIT: usize = 8;

pub(super) fn group_by_package(graph: &mut BazelGraph) -> Result<(), Error> {
    if graph.nodes().all(|node| node.kind == NodeKind::Aggregate) {
        return Ok(());
    }

    let mut grouped = BazelGraph::default();
    let mut groups = HashMap::new();
    let mut destinations = vec![Index::end(); graph.inner.node_bound()];
    for index in graph.inner.node_indices() {
        use std::collections::hash_map::Entry;

        let member = &graph.inner[index];
        let key = (member.repository.as_deref(), member.package.as_str());
        let group = match groups.entry(key) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => *entry.insert(grouped.add_node(Node {
                label: Arc::from(format!("package:{}//{}", key.0.unwrap_or(""), key.1)),
                kind: NodeKind::Aggregate,
                repository: member.repository.clone(),
                package: member.package.clone(),
                rule_class: None,
                location: None,
                aggregate: Some(Aggregate {
                    member_count: 0,
                    member_sample: Vec::new(),
                }),
            })?),
        };
        let provenance = grouped.inner[group]
            .aggregate
            .as_mut()
            .expect("group node has provenance");
        provenance.member_count += 1;
        let sample = &mut provenance.member_sample;
        let position = sample.partition_point(|label| label < &member.label);
        if position < MEMBER_SAMPLE_LIMIT {
            sample.insert(position, Arc::clone(&member.label));
            sample.truncate(MEMBER_SAMPLE_LIMIT);
        }
        destinations[index.index()] = group;
    }

    let mut counts = HashMap::new();
    for edge in graph.inner.edge_references() {
        let source = destinations[edge.source().index()];
        let target = destinations[edge.target().index()];
        if source != target {
            let weight = edge.weight();
            *counts.entry((source, target, weight.kind)).or_insert(0) += weight.original_count;
        }
    }
    for ((source, target, kind), original_count) in counts {
        grouped.inner.add_edge(
            source,
            target,
            Edge {
                kind,
                original_count,
            },
        );
    }

    *graph = grouped;
    Ok(())
}
