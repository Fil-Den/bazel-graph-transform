use std::io::{self, Write};

use super::MemberSample;
use crate::BazelGraph;

/// Controls which attributes appear in the Cosmograph points table.
#[derive(Clone, Debug, Default)]
pub struct CosmographOptions {
    /// Include locations as received from Bazel, which can contain absolute paths.
    pub include_locations: bool,
}

impl BazelGraph {
    /// Write Cosmograph points and links as separate CSV tables in stable order.
    /// Each point's label is its ID and is used directly in link endpoints.
    pub fn write_cosmograph(
        &self,
        mut points: impl Write,
        mut links: impl Write,
        options: &CosmographOptions,
    ) -> io::Result<()> {
        let (nodes, edges) = self.ordered_graph();
        write!(
            points,
            "id,kind,rule_class,repository,package,is_external,member_count,member_sample"
        )?;
        if options.include_locations {
            write!(points, ",location")?;
        }
        writeln!(points)?;
        for &index in &nodes {
            let node = &self.inner[index];
            let (count, sample) = match &node.aggregate {
                Some(group) => (
                    group.member_count.to_string(),
                    serde_json::to_string(&MemberSample(&group.member_sample))?,
                ),
                None => (String::new(), String::new()),
            };
            let fields = [
                node.label.as_ref(),
                node.kind.as_str(),
                node.rule_class.as_deref().unwrap_or_default(),
                node.repository.as_deref().unwrap_or_default(),
                &node.package,
                if node.repository.is_some() {
                    "true"
                } else {
                    "false"
                },
                &count,
                &sample,
            ];
            let location = options
                .include_locations
                .then_some(node.location.as_deref().unwrap_or_default());
            write_row(&mut points, fields.into_iter().chain(location))?;
        }

        writeln!(links, "source,target,kind,original_count")?;
        for entry in edges {
            write_row(
                &mut links,
                [
                    self.inner[nodes[entry.s]].label.as_ref(),
                    self.inner[nodes[entry.t]].label.as_ref(),
                    entry.edge.kind.as_str(),
                    &entry.edge.original_count.to_string(),
                ],
            )?;
        }
        Ok(())
    }
}

fn write_row<'a>(
    writer: &mut impl Write,
    fields: impl IntoIterator<Item = &'a str>,
) -> io::Result<()> {
    for (index, value) in fields.into_iter().enumerate() {
        if index != 0 {
            writer.write_all(b",")?;
        }
        if value.contains([',', '"', '\r', '\n']) {
            write!(writer, "\"{}\"", value.replace('"', "\"\""))?;
        } else {
            writer.write_all(value.as_bytes())?;
        }
    }
    writeln!(writer)
}
