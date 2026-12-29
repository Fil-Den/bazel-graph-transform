//! Single-stage benchmark. Run each stage in a fresh process for peak RSS.

use std::{env, io, time::Instant};

use bazel_graph::{
    transform::{apply, Direction, Transform},
    BazelGraph, Cx2Options, ImportOptions,
};
use prost::Message;
use query_schema::blaze_query::{target::Discriminator, QueryResult, Rule, Target};

fn label(index: usize) -> String {
    let repository = if (index / 32) % 8 == 7 {
        "@external"
    } else {
        ""
    };
    format!("{repository}//pkg{}:t{index}", index / 32)
}

fn synthetic_query(nodes: usize) -> Vec<u8> {
    let target = (0..nodes)
        .map(|index| Target {
            r#type: Discriminator::Rule as i32,
            rule: Some(Rule {
                name: label(index),
                rule_class: "cc_library".into(),
                rule_input: [1, 2, 8]
                    .into_iter()
                    .map(|offset| index + offset)
                    .filter(|&next| next < nodes)
                    .map(label)
                    .collect(),
                ..Rule::default()
            }),
            ..Target::default()
        })
        .collect();
    QueryResult { target }.encode_to_vec()
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [stage, nodes] = args.as_slice() else {
        return Err(
            "usage: graph_benchmark <import|export|filter|traverse|aggregate|reduce> <nodes>"
                .into(),
        );
    };
    let nodes: usize = nodes.parse()?;
    if nodes == 0 {
        return Err("node count must be positive".into());
    }
    let proto = synthetic_query(nodes);
    let options = ImportOptions::default();
    let (elapsed, graph) = if stage == "import" {
        let start = Instant::now();
        let graph = BazelGraph::from_proto_bytes(&proto, &options)?.graph;
        (start.elapsed(), graph)
    } else {
        let mut graph = BazelGraph::from_proto_bytes(&proto, &options)?.graph;
        drop(proto);
        let start = Instant::now();
        match stage.as_str() {
            "export" => graph.write_cx2(io::sink(), &Cx2Options::default())?,
            "filter" => apply(&mut graph, &[Transform::ExcludeExternal])?,
            "traverse" => apply(
                &mut graph,
                &[Transform::Traverse {
                    root: label(0),
                    depth: nodes / 16,
                    direction: Direction::Dependencies,
                }],
            )?,
            "aggregate" => apply(&mut graph, &[Transform::GroupByPackage])?,
            "reduce" => apply(&mut graph, &[Transform::TransitiveReduction])?,
            _ => return Err(format!("unknown benchmark stage {stage:?}").into()),
        }
        (start.elapsed(), graph)
    };
    println!(
        "{stage}\t{nodes}\t{:.6}\t{}\t{}",
        elapsed.as_secs_f64(),
        graph.node_count(),
        graph.edge_count()
    );
    Ok(())
}
