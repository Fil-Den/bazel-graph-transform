//! Import an unconfigured Bazel query graph, transform it, and write CX2 or Cosmograph CSV.
//!
//! ```no_run
//! use bazel_graph::{BazelGraph, Cx2Options, ImportOptions};
//! use bazel_graph::transform::{self, Transform};
//!
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let report = BazelGraph::from_proto_file("graph.pb", &ImportOptions::default())?;
//! let mut graph = report.graph;
//! transform::apply(&mut graph, &[Transform::ExcludeExternal])?;
//! graph.write_cx2(std::fs::File::create("graph.cx2")?, &Cx2Options::default())?;
//! # Ok(())
//! # }
//! ```

mod error;
mod export;
mod graph;
mod import;
mod label;
pub mod transform;

pub use error::Error;
pub use export::{CosmographOptions, Cx2Options};
pub use graph::{Aggregate, BazelGraph, Edge, EdgeKind, EdgeRef, Node, NodeKind};
pub use import::{ImportOptions, ImportReport, MissingReference, MissingTargets};
pub use label::{Label, PackagePrefix};

const QUERY_DESCRIPTOR: &[u8] = include_bytes!("../proto/query_schema-descriptor-set.proto.bin");
