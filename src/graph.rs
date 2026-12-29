use std::{collections::HashMap, sync::Arc};

use petgraph::{
    stable_graph::{NodeIndex, StableGraph},
    visit::{EdgeRef as _, IntoEdgeReferences},
    Directed,
};

use crate::{Error, Label};

pub(crate) type Index = NodeIndex<usize>;
pub(crate) type Graph = StableGraph<Node, Edge, Directed, usize>;

/// A target or package aggregate in the graph.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Node {
    /// Exact Bazel label or stable package aggregate identity.
    pub label: Arc<str>,
    pub kind: NodeKind,
    pub rule_class: Option<String>,
    /// Exact repository qualifier, including `@` or `@@`, if external.
    pub repository: Option<String>,
    pub package: String,
    pub location: Option<String>,
    pub aggregate: Option<Aggregate>,
}

/// Package aggregation provenance. The sample contains up to eight lexicographically
/// smallest member labels. Use a clone of the original graph for full drill-down.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Aggregate {
    pub member_count: usize,
    pub member_sample: Vec<Arc<str>>,
}

/// The category of a graph node.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub enum NodeKind {
    Rule,
    SourceFile,
    GeneratedFile,
    PackageGroup,
    EnvironmentGroup,
    MissingTarget,
    Aggregate,
}

impl NodeKind {
    /// Stable name used in the CLI and CX2 output.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Rule => "rule",
            Self::SourceFile => "source-file",
            Self::GeneratedFile => "generated-file",
            Self::PackageGroup => "package-group",
            Self::EnvironmentGroup => "environment-group",
            Self::MissingTarget => "missing-target",
            Self::Aggregate => "aggregate",
        }
    }
}

/// The relationship represented by a directed edge.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum EdgeKind {
    Dependency,
    GeneratedBy,
}

impl EdgeKind {
    /// Stable CX2 interaction name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Dependency => "dependency",
            Self::GeneratedBy => "generated-by",
        }
    }
}

/// Edge attributes. An aggregate edge counts the original edges of the same kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Edge {
    pub kind: EdgeKind,
    pub original_count: usize,
}

/// An edge and its endpoints. The source depends on the target.
#[derive(Clone, Copy, Debug)]
pub struct EdgeRef<'a> {
    pub source: &'a Node,
    pub target: &'a Node,
    pub edge: &'a Edge,
}

/// A directed target graph. Clone the graph to retain it before mutating transformations.
#[derive(Clone, Debug, Default)]
pub struct BazelGraph {
    pub(crate) inner: Graph,
    by_label: HashMap<Arc<str>, Index>,
}

impl BazelGraph {
    pub fn node_count(&self) -> usize {
        self.inner.node_count()
    }

    pub fn edge_count(&self) -> usize {
        self.inner.edge_count()
    }

    pub fn node(&self, label: &str) -> Option<&Node> {
        self.index(label).map(|index| &self.inner[index])
    }

    /// Iterate over nodes in internal order. CX2 export sorts by identity.
    pub fn nodes(&self) -> impl Iterator<Item = &Node> {
        self.inner.node_weights()
    }

    /// Iterate over edges in internal order. CX2 export sorts by endpoint identities.
    pub fn edges(&self) -> impl Iterator<Item = EdgeRef<'_>> {
        self.inner.edge_references().map(|edge| EdgeRef {
            source: &self.inner[edge.source()],
            target: &self.inner[edge.target()],
            edge: edge.weight(),
        })
    }

    /// Keep the induced graph of nodes matching the predicate and remove incident edges.
    pub fn retain_nodes(&mut self, mut keep: impl FnMut(&Node) -> bool) {
        self.retain_indices(|_, node| keep(node));
    }

    pub(crate) fn retain_indices(&mut self, mut keep: impl FnMut(Index, &Node) -> bool) {
        self.inner.retain_nodes(|graph, index| {
            let node = &graph[index];
            if keep(index, node) {
                true
            } else {
                self.by_label.remove(&node.label);
                false
            }
        });
    }

    pub(crate) fn index(&self, label: &str) -> Option<Index> {
        self.by_label.get(label).copied()
    }

    pub(crate) fn add_node(&mut self, node: Node) -> Result<Index, Error> {
        use std::collections::hash_map::Entry;

        match self.by_label.entry(Arc::clone(&node.label)) {
            Entry::Occupied(entry) => Err(Error::DuplicateTarget(entry.key().to_string())),
            Entry::Vacant(entry) => Ok(*entry.insert(self.inner.add_node(node))),
        }
    }
}

impl Node {
    pub(crate) fn target(
        label: &str,
        kind: NodeKind,
        rule_class: Option<String>,
        location: Option<String>,
    ) -> Result<Self, Error> {
        let parts = Label::parse(label)?;
        Ok(Self {
            label: Arc::from(label),
            kind,
            rule_class,
            repository: parts.repository.map(str::to_owned),
            package: parts.package.to_owned(),
            location,
            aggregate: None,
        })
    }
}
