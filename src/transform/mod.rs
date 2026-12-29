//! Ordered, opt-in operations on a mutable graph.

mod aggregate;
mod reduction;
mod traversal;

use std::collections::HashSet;

use crate::{BazelGraph, Error, NodeKind, PackagePrefix};

/// Follow outgoing edges for dependencies or incoming edges for dependents.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Direction {
    Dependencies,
    Dependents,
}

/// One operation in an ordered graph transformation pipeline.
#[derive(Clone, Debug, Eq, PartialEq)]
#[non_exhaustive]
pub enum Transform {
    ExcludeExternal,
    KeepKinds(Vec<NodeKind>),
    ExcludeKinds(Vec<NodeKind>),
    KeepRuleClasses(Vec<String>),
    ExcludeRuleClasses(Vec<String>),
    KeepPackage(PackagePrefix),
    /// Remove nodes in a package subtree and their incident edges.
    ExcludeByPrefix(PackagePrefix),
    /// Replace a package subtree with one aggregate, retaining nodes outside it.
    MergeByPrefix(PackagePrefix),
    /// Group by repository and at most this many package segments. Zero groups by repository.
    MergeByPackageDepth(usize),
    /// Keep the induced graph on nodes within `depth` steps from the exact root identity.
    Traverse {
        root: String,
        depth: usize,
        direction: Direction,
    },
    /// Replace packages with aggregate nodes and drop edges within each package.
    GroupByPackage,
    /// Reduce a dependency-only DAG while preserving reachability.
    TransitiveReduction,
}

/// Apply transformations to `graph` in order. An empty slice leaves the graph
/// unchanged. On error, prior successful transformations remain applied.
pub fn apply(graph: &mut BazelGraph, transforms: &[Transform]) -> Result<(), Error> {
    for transform in transforms {
        match transform {
            Transform::ExcludeExternal => graph.retain_nodes(|node| node.repository.is_none()),
            Transform::KeepKinds(kinds) => {
                let kinds: HashSet<_> = kinds.iter().copied().collect();
                graph.retain_nodes(|node| kinds.contains(&node.kind));
            }
            Transform::ExcludeKinds(kinds) => {
                let kinds: HashSet<_> = kinds.iter().copied().collect();
                graph.retain_nodes(|node| !kinds.contains(&node.kind));
            }
            Transform::KeepRuleClasses(classes) => {
                let classes: HashSet<_> = classes.iter().map(String::as_str).collect();
                graph.retain_nodes(|node| {
                    node.rule_class
                        .as_deref()
                        .is_some_and(|class| classes.contains(class))
                });
            }
            Transform::ExcludeRuleClasses(classes) => {
                let classes: HashSet<_> = classes.iter().map(String::as_str).collect();
                graph.retain_nodes(|node| {
                    !node
                        .rule_class
                        .as_deref()
                        .is_some_and(|class| classes.contains(class))
                });
            }
            Transform::KeepPackage(prefix) => {
                graph
                    .retain_nodes(|node| prefix.matches(node.repository.as_deref(), &node.package));
            }
            Transform::ExcludeByPrefix(prefix) => {
                graph.retain_nodes(|node| {
                    !prefix.matches(node.repository.as_deref(), &node.package)
                });
            }
            Transform::MergeByPrefix(prefix) => {
                *graph = aggregate::merge(graph, |node| {
                    prefix
                        .matches(node.repository.as_deref(), &node.package)
                        .then_some(prefix.package())
                })?;
            }
            Transform::MergeByPackageDepth(depth) => {
                *graph = aggregate::merge(graph, |node| {
                    Some(aggregate::package_at_depth(&node.package, *depth))
                })?;
            }
            Transform::Traverse {
                root,
                depth,
                direction,
            } => {
                traversal::retain_reachable(graph, root, *depth, *direction)?;
            }
            Transform::GroupByPackage => {
                if graph.nodes().any(|node| node.kind != NodeKind::Aggregate) {
                    *graph = aggregate::merge(graph, |node| Some(&node.package))?;
                }
            }
            Transform::TransitiveReduction => reduction::reduce(graph)?,
        }
    }
    Ok(())
}
