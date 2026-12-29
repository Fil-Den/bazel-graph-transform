use std::{
    collections::{BTreeSet, HashSet},
    fs,
    path::Path,
    sync::OnceLock,
};

use prost::{
    encoding::{decode_key, decode_varint, skip_field, DecodeContext, WireType},
    Message,
};
use prost_types::FileDescriptorSet;
use query_schema::blaze_query::{target::Discriminator, QueryResult, Target};

use crate::{
    graph::Index, BazelGraph, Edge, EdgeKind, Error, Label, Node, NodeKind, QUERY_DESCRIPTOR,
};

const MISSING_SAMPLE_LIMIT: usize = 8;

/// How to handle dependencies or producers absent from the returned targets.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum MissingTargets {
    /// Keep the induced graph on the returned targets.
    #[default]
    Skip,
    /// Add one marked node per distinct missing label and preserve its incident references.
    Placeholder,
    /// Fail when a target references an absent label.
    Error,
}

#[derive(Clone, Debug, Default)]
pub struct ImportOptions {
    pub missing_targets: MissingTargets,
}

/// An edge to a label Bazel did not return in the query.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct MissingReference {
    pub source: String,
    pub target: String,
    pub kind: EdgeKind,
}

#[derive(Clone, Debug)]
pub struct ImportReport {
    pub graph: BazelGraph,
    /// Count of distinct missing relationships, including those represented by placeholders.
    pub missing_reference_count: usize,
    /// Up to eight distinct examples, ordered by source, target, and edge kind.
    pub missing_reference_sample: Vec<MissingReference>,
}

impl BazelGraph {
    /// Read a binary `bazel query --output=proto` result from disk.
    pub fn from_proto_file(
        path: impl AsRef<Path>,
        options: &ImportOptions,
    ) -> Result<ImportReport, Error> {
        let path = path.as_ref();
        let data = fs::read(path).map_err(|source| Error::ReadProto {
            path: path.to_owned(),
            source,
        })?;
        Self::from_proto_bytes(&data, options)
    }

    /// Import an unconfigured QueryResult. Rule inputs and generated-file producers
    /// are the sources of edges. Empty protobuf bytes represent an empty query.
    pub fn from_proto_bytes(data: &[u8], options: &ImportOptions) -> Result<ImportReport, Error> {
        let mut query = QueryResult::decode(data)?;
        check_discriminators(data)?;

        let mut graph = Self::default();
        let indices = query
            .target
            .iter_mut()
            .enumerate()
            .map(|(index, target)| graph.add_node(read_node(index, target)?))
            .collect::<Result<Vec<_>, _>>()?;

        let mut missing = Missing::default();
        let mut seen_inputs = HashSet::new();
        for (source, target) in indices.into_iter().zip(&query.target) {
            if let Some(rule) = &target.rule {
                for input in &rule.rule_input {
                    if seen_inputs.insert(input.as_str()) {
                        missing.connect(
                            &mut graph,
                            source,
                            input,
                            EdgeKind::Dependency,
                            options,
                        )?;
                    }
                }
                seen_inputs.clear();
            }
            if let Some(file) = &target.generated_file {
                missing.connect(
                    &mut graph,
                    source,
                    &file.generating_rule,
                    EdgeKind::GeneratedBy,
                    options,
                )?;
            }
        }

        Ok(ImportReport {
            graph,
            missing_reference_count: missing.count,
            missing_reference_sample: missing.sample.into_iter().collect(),
        })
    }
}

fn read_node(index: usize, target: &mut Target) -> Result<Node, Error> {
    use Discriminator::*;
    let kind = Discriminator::try_from(target.r#type).map_err(|_| Error::UnknownDiscriminator {
        index,
        value: target.r#type,
    })?;
    let (label, node_kind, class, location) = match (
        kind,
        &mut target.rule,
        &mut target.source_file,
        &mut target.generated_file,
        &target.package_group,
        &target.environment_group,
    ) {
        (Rule, Some(rule), None, None, None, None) => {
            if rule.rule_class.is_empty() {
                return Err(Error::InvalidTargetField {
                    index,
                    field: "rule.rule_class",
                });
            }
            (
                &rule.name,
                NodeKind::Rule,
                Some(std::mem::take(&mut rule.rule_class)),
                rule.location.take(),
            )
        }
        (SourceFile, None, Some(file), None, None, None) => {
            (&file.name, NodeKind::SourceFile, None, file.location.take())
        }
        (GeneratedFile, None, None, Some(file), None, None) => {
            if file.generating_rule.is_empty() {
                return Err(Error::InvalidTargetField {
                    index,
                    field: "generated_file.generating_rule",
                });
            }
            (
                &file.name,
                NodeKind::GeneratedFile,
                None,
                file.location.take(),
            )
        }
        (PackageGroup, None, None, None, Some(group), None) => {
            (&group.name, NodeKind::PackageGroup, None, None)
        }
        (EnvironmentGroup, None, None, None, None, Some(group)) => {
            (&group.name, NodeKind::EnvironmentGroup, None, None)
        }
        _ => {
            return Err(Error::InvalidTargetPayload {
                index,
                kind: kind.as_str_name(),
            })
        }
    };
    if label.is_empty() {
        return Err(Error::InvalidTargetField {
            index,
            field: "name",
        });
    }
    Node::target(
        label,
        node_kind,
        class,
        location.filter(|value| !value.is_empty()),
    )
}

#[derive(Default)]
struct Missing {
    count: usize,
    sample: BTreeSet<MissingReference>,
}

impl Missing {
    fn connect(
        &mut self,
        graph: &mut BazelGraph,
        source: Index,
        label: &str,
        kind: EdgeKind,
        options: &ImportOptions,
    ) -> Result<(), Error> {
        let destination = graph.index(label);
        let target =
            match destination.filter(|&index| graph.inner[index].kind != NodeKind::MissingTarget) {
                Some(target) => {
                    if kind == EdgeKind::GeneratedBy && graph.inner[target].kind != NodeKind::Rule {
                        return Err(Error::InvalidProducer {
                            file: graph.inner[source].label.to_string(),
                            producer: label.to_owned(),
                        });
                    }
                    target
                }
                None => {
                    Label::parse(label)?;
                    match options.missing_targets {
                        MissingTargets::Error => {
                            return Err(Error::MissingTarget {
                                source_label: graph.inner[source].label.to_string(),
                                target: label.to_owned(),
                            })
                        }
                        MissingTargets::Skip => {
                            self.record(&graph.inner[source].label, label, kind);
                            return Ok(());
                        }
                        MissingTargets::Placeholder => {
                            self.record(&graph.inner[source].label, label, kind);
                            match destination {
                                Some(target) => target,
                                None => graph.add_node(Node::target(
                                    label,
                                    NodeKind::MissingTarget,
                                    None,
                                    None,
                                )?)?,
                            }
                        }
                    }
                }
            };
        graph.inner.add_edge(
            source,
            target,
            Edge {
                kind,
                original_count: 1,
            },
        );
        Ok(())
    }

    fn record(&mut self, source: &str, target: &str, kind: EdgeKind) {
        self.count += 1;
        if self.sample.len() < MISSING_SAMPLE_LIMIT
            || self.sample.last().is_some_and(|last| {
                (source, target, kind) < (last.source.as_str(), last.target.as_str(), last.kind)
            })
        {
            self.sample.insert(MissingReference {
                source: source.to_owned(),
                target: target.to_owned(),
                kind,
            });
            if self.sample.len() > MISSING_SAMPLE_LIMIT {
                self.sample.pop_last();
            }
        }
    }
}

// Prost uses the first enum variant as the default for an absent proto2 required enum.
// Inspect the two envelope fields on the wire to distinguish absence from an explicit RULE.
// The tags come from the same Bazel-generated descriptor used to compile the bindings.
fn check_discriminators(mut data: &[u8]) -> Result<(), Error> {
    static TAGS: OnceLock<Option<(u32, u32)>> = OnceLock::new();
    let &(targets, discriminator) = TAGS
        .get_or_init(|| {
            let descriptor = FileDescriptorSet::decode(QUERY_DESCRIPTOR).ok()?;
            let tag = |message: &str, field: &str| {
                let number = descriptor
                    .file
                    .iter()
                    .flat_map(|file| &file.message_type)
                    .find(|ty| ty.name.as_deref() == Some(message))?
                    .field
                    .iter()
                    .find(|candidate| candidate.name.as_deref() == Some(field))?
                    .number?;
                u32::try_from(number).ok()
            };
            Some((tag("QueryResult", "target")?, tag("Target", "type")?))
        })
        .as_ref()
        .ok_or(Error::InvalidSchema)?;

    let mut index = 0;
    while !data.is_empty() {
        let (tag, wire) = decode_key(&mut data)?;
        if tag != targets {
            skip_field(wire, tag, &mut data, DecodeContext::default())?;
            continue;
        }
        // QueryResult::decode already validated the wire type and length.
        let len = decode_varint(&mut data)? as usize;
        let (mut target, rest) = data.split_at(len);
        data = rest;
        loop {
            if target.is_empty() {
                return Err(Error::MissingDiscriminator { index });
            }
            let (tag, wire) = decode_key(&mut target)?;
            if tag == discriminator && wire == WireType::Varint {
                break;
            }
            skip_field(wire, tag, &mut target, DecodeContext::default())?;
        }
        index += 1;
    }
    Ok(())
}
