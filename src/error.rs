use std::{io, path::PathBuf};

use thiserror::Error;

/// An import, export, or transformation failure.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum Error {
    #[error("could not read query protobuf {path:?}: {source}")]
    ReadProto {
        path: PathBuf,
        #[source]
        source: io::Error,
    },

    #[error("invalid Bazel QueryResult protobuf: {0}")]
    Decode(#[from] prost::DecodeError),

    #[error("the embedded Bazel query schema is invalid")]
    InvalidSchema,

    #[error("target {index} has no discriminator")]
    MissingDiscriminator { index: usize },

    #[error("target {index} has unknown discriminator {value}")]
    UnknownDiscriminator { index: usize, value: i32 },

    #[error("target {index} must have exactly the {kind} payload")]
    InvalidTargetPayload { index: usize, kind: &'static str },

    #[error("target {index} has a missing or invalid required field {field}")]
    InvalidTargetField { index: usize, field: &'static str },

    #[error("duplicate target definition for {0}")]
    DuplicateTarget(String),

    #[error("invalid Bazel label {0:?}; use an absolute label such as //app:main")]
    InvalidLabel(String),

    #[error("invalid Bazel package {0:?}; use an absolute package such as //lib")]
    InvalidPackage(String),

    #[error("{source_label} references absent target {target}; query for its dependencies or use another missing-target policy")]
    MissingTarget {
        source_label: String,
        target: String,
    },

    #[error("generated file {file} refers to {producer}, which is not a rule")]
    InvalidProducer { file: String, producer: String },

    #[error("traversal root {0} is absent from the graph")]
    UnknownRoot(String),

    #[error("transitive reduction requires an acyclic graph")]
    CyclicGraph,

    #[error("transitive reduction requires dependency edges only")]
    UnsupportedReductionEdges,

    #[error("could not serialize CX2: {0}")]
    Export(#[from] serde_json::Error),
}
