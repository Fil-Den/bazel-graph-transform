use std::{collections::HashMap, sync::Arc};

use petgraph::visit::{EdgeRef as _, IntoEdgeReferences, NodeIndexable};

use crate::{graph::Index, Aggregate, BazelGraph, Edge, Error, Node, NodeKind};

const MEMBER_SAMPLE_LIMIT: usize = 8;

pub(super) fn package_at_depth(package: &str, depth: usize) -> &str {
    if depth == 0 {
        return "";
    }
    let end = package
        .match_indices('/')
        .nth(depth - 1)
        .map_or(package.len(), |(end, _)| end);
    &package[..end]
}

pub(super) fn merge<'a>(
    graph: &'a BazelGraph,
    mut group_package: impl FnMut(&'a Node) -> Option<&'a str>,
) -> Result<BazelGraph, Error> {
    let mut grouped = BazelGraph::default();
    let mut groups = HashMap::new();
    let mut destinations = vec![Index::end(); graph.inner.node_bound()];
    for index in graph.inner.node_indices() {
        use std::collections::hash_map::Entry;

        let member = &graph.inner[index];
        let Some(package) = group_package(member) else {
            destinations[index.index()] = grouped.add_node(member.clone())?;
            continue;
        };
        let key = (member.repository.as_deref(), package);
        let group = match groups.entry(key) {
            Entry::Occupied(entry) => *entry.get(),
            Entry::Vacant(entry) => *entry.insert(grouped.add_node(Node {
                label: Arc::from(format!("package:{}//{}", key.0.unwrap_or(""), key.1)),
                kind: NodeKind::Aggregate,
                repository: member.repository.clone(),
                package: package.to_owned(),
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
        let (member_count, member_sample) = match &member.aggregate {
            Some(aggregate) => (aggregate.member_count, aggregate.member_sample.as_slice()),
            None => (1, std::slice::from_ref(&member.label)),
        };
        provenance.member_count += member_count;
        let sample = &mut provenance.member_sample;
        for label in member_sample {
            let position = sample.partition_point(|existing| existing < label);
            if position < MEMBER_SAMPLE_LIMIT {
                sample.insert(position, Arc::clone(label));
                sample.truncate(MEMBER_SAMPLE_LIMIT);
            }
        }
        destinations[index.index()] = group;
    }

    let mut counts = HashMap::new();
    for edge in graph.inner.edge_references() {
        let source = destinations[edge.source().index()];
        let target = destinations[edge.target().index()];
        if source != target || grouped.inner[source].kind != NodeKind::Aggregate {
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

    Ok(grouped)
}
