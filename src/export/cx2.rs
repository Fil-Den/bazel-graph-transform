use std::io::Write;

use petgraph::visit::{EdgeRef as _, IntoEdgeReferences, NodeIndexable};
use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::{graph::Index, BazelGraph, Edge, Error, Node};

/// Controls which graph attributes are exported.
#[derive(Clone, Debug, Default)]
pub struct Cx2Options {
    /// Include locations as received from Bazel, which can contain absolute paths.
    pub include_locations: bool,
}

impl BazelGraph {
    /// Write a deterministic, unfragmented CX2 document to a writer.
    pub fn write_cx2(&self, writer: impl Write, options: &Cx2Options) -> Result<(), Error> {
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

        let declarations = [Declarations::new()];
        let document = (
            Descriptor {
                cx_version: "2.0",
                has_fragments: false,
            },
            Aspect::Metadata([
                Metadata {
                    name: "attributeDeclarations",
                    element_count: 1,
                },
                Metadata {
                    name: "networkAttributes",
                    element_count: 1,
                },
                Metadata {
                    name: "nodes",
                    element_count: nodes.len(),
                },
                Metadata {
                    name: "edges",
                    element_count: edges.len(),
                },
            ]),
            Aspect::AttributeDeclarations(&declarations),
            Aspect::NetworkAttributes([NetworkAttributes {
                name: "Bazel query",
            }]),
            Aspect::Nodes(Nodes {
                graph: self,
                indices: &nodes,
                options,
            }),
            Aspect::Edges(Edges(&edges)),
            Aspect::Status([Status {
                error: "",
                success: true,
            }]),
        );
        serde_json::to_writer(writer, &document)?;
        Ok(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Descriptor {
    #[serde(rename = "CXVersion")]
    cx_version: &'static str,
    has_fragments: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
enum Aspect<'a> {
    #[serde(rename = "metaData")]
    Metadata([Metadata; 4]),
    AttributeDeclarations(&'a [Declarations; 1]),
    NetworkAttributes([NetworkAttributes; 1]),
    Nodes(Nodes<'a>),
    Edges(Edges<'a>),
    Status([Status; 1]),
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Metadata {
    name: &'static str,
    element_count: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Declarations {
    network_attributes: Attributes<1>,
    nodes: Attributes<9>,
    edges: Attributes<2>,
}

#[derive(Clone, Copy, Serialize)]
struct Declaration {
    d: &'static str,
}

impl Declarations {
    fn new() -> Self {
        let string = Declaration { d: "string" };
        let boolean = Declaration { d: "boolean" };
        let long = Declaration { d: "long" };
        Self {
            network_attributes: Attributes([("name", string)]),
            nodes: Attributes([
                ("name", string),
                ("kind", string),
                ("rule_class", string),
                ("repository", string),
                ("package", string),
                ("is_external", boolean),
                ("location", string),
                ("member_count", long),
                (
                    "member_sample",
                    Declaration {
                        d: "list_of_string",
                    },
                ),
            ]),
            edges: Attributes([("interaction", string), ("original_count", long)]),
        }
    }
}

struct Attributes<const N: usize>([(&'static str, Declaration); N]);

impl<const N: usize> Serialize for Attributes<N> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(N))?;
        for (name, declaration) in self.0 {
            map.serialize_entry(name, &declaration)?;
        }
        map.end()
    }
}

#[derive(Serialize)]
struct NetworkAttributes {
    name: &'static str,
}

struct Nodes<'a> {
    graph: &'a BazelGraph,
    indices: &'a [Index],
    options: &'a Cx2Options,
}

impl Serialize for Nodes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.indices
                .iter()
                .enumerate()
                .map(|(id, &index)| NodeRecord {
                    id,
                    v: NodeAttrs::new(&self.graph.inner[index], self.options),
                }),
        )
    }
}

#[derive(Serialize)]
struct NodeRecord<'a> {
    id: usize,
    v: NodeAttrs<'a>,
}

#[derive(Serialize)]
struct NodeAttrs<'a> {
    name: &'a str,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    rule_class: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    repository: Option<&'a str>,
    package: &'a str,
    is_external: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    location: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_count: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    member_sample: Option<MemberSample<'a>>,
}

impl<'a> NodeAttrs<'a> {
    fn new(node: &'a Node, options: &Cx2Options) -> Self {
        Self {
            name: &node.label,
            kind: node.kind.as_str(),
            rule_class: node.rule_class.as_deref(),
            repository: node.repository.as_deref(),
            package: &node.package,
            is_external: node.repository.is_some(),
            location: if options.include_locations {
                node.location.as_deref()
            } else {
                None
            },
            member_count: node.aggregate.as_ref().map(|group| group.member_count),
            member_sample: node
                .aggregate
                .as_ref()
                .map(|group| MemberSample(&group.member_sample)),
        }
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

struct Edges<'a>(&'a [EdgeEntry]);

impl Serialize for Edges<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().enumerate().map(|(id, entry)| EdgeRecord {
            id,
            s: entry.s,
            t: entry.t,
            v: EdgeAttrs {
                interaction: entry.edge.kind.as_str(),
                original_count: entry.edge.original_count,
            },
        }))
    }
}

#[derive(Serialize)]
struct EdgeRecord {
    id: usize,
    s: usize,
    t: usize,
    v: EdgeAttrs,
}

#[derive(Serialize)]
struct EdgeAttrs {
    interaction: &'static str,
    original_count: usize,
}

#[derive(Serialize)]
struct Status {
    error: &'static str,
    success: bool,
}
