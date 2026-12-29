use bazel_graph::{BazelGraph, Cx2Options, ImportOptions};
use prost::Message;
use query_schema::blaze_query::{target::Discriminator, GeneratedFile, QueryResult, Rule, Target};
use serde_json::Value;

fn graph(reverse: bool) -> BazelGraph {
    let mut input = vec![
        "//z:target".into(),
        "//a:isolated".into(),
        "//z:target".into(),
    ];
    if reverse {
        input.reverse();
        input.rotate_left(1);
    }
    let mut targets = vec![
        Target {
            r#type: Discriminator::Rule as i32,
            rule: Some(Rule {
                name: "@ext//app:main".into(),
                rule_class: "filegroup".into(),
                location: Some("/private/BUILD:1:1".into()),
                rule_input: input,
                ..Rule::default()
            }),
            ..Target::default()
        },
        Target {
            r#type: Discriminator::Rule as i32,
            rule: Some(Rule {
                name: "//a:isolated".into(),
                rule_class: "genrule".into(),
                ..Rule::default()
            }),
            ..Target::default()
        },
        Target {
            r#type: Discriminator::GeneratedFile as i32,
            generated_file: Some(GeneratedFile {
                name: "//z:target".into(),
                generating_rule: "//a:isolated".into(),
                location: None,
            }),
            ..Target::default()
        },
    ];
    if reverse {
        targets.reverse();
    }
    BazelGraph::from_proto_bytes(
        &QueryResult { target: targets }.encode_to_vec(),
        &ImportOptions::default(),
    )
    .unwrap()
    .graph
}

fn export(graph: &BazelGraph, include_locations: bool) -> Vec<u8> {
    let mut result = Vec::new();
    graph
        .write_cx2(&mut result, &Cx2Options { include_locations })
        .unwrap();
    result
}

fn aspect<'a>(cx2: &'a Value, name: &str) -> &'a [Value] {
    cx2.as_array()
        .unwrap()
        .iter()
        .find_map(|block| block.get(name))
        .unwrap()
        .as_array()
        .unwrap()
}

#[test]
fn cx2_aspects_have_declared_types_and_exact_ids() {
    let graph = graph(false);
    let bytes = export(&graph, false);
    assert_eq!(bytes, export(&self::graph(true), false));
    let cx2: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(cx2[0]["CXVersion"], "2.0");
    assert_eq!(cx2[0]["hasFragments"], false);
    assert_eq!(
        cx2.as_array().unwrap().last().unwrap()["status"][0]["success"],
        true
    );
    for meta in aspect(&cx2, "metaData") {
        assert_eq!(
            meta["elementCount"].as_u64().unwrap() as usize,
            aspect(&cx2, meta["name"].as_str().unwrap()).len()
        );
    }
    let declarations = &aspect(&cx2, "attributeDeclarations")[0];
    for kind in ["nodes", "edges", "networkAttributes"] {
        for (index, item) in aspect(&cx2, kind).iter().enumerate() {
            if kind != "networkAttributes" {
                assert_eq!(item["id"], index);
            }
            if kind == "edges" {
                for key in ["s", "t"] {
                    assert!(item[key].as_u64().unwrap() < graph.node_count() as u64);
                }
            }
            let values = if kind == "networkAttributes" {
                item
            } else {
                &item["v"]
            };
            for (name, value) in values.as_object().unwrap() {
                match declarations[kind][name]["d"].as_str().unwrap() {
                    "string" => assert!(value.is_string()),
                    "boolean" => assert!(value.is_boolean()),
                    "long" => assert!(value.is_u64()),
                    other => panic!("unexpected attribute type {other}"),
                }
            }
        }
    }
    let nodes = aspect(&cx2, "nodes");
    assert_eq!(nodes[0]["v"]["name"], "//a:isolated");
    assert_eq!(nodes[1]["v"]["name"], "//z:target");
    assert_eq!(nodes[2]["v"]["name"], "@ext//app:main");
    assert_eq!(nodes[2]["v"]["is_external"], true);
    assert!(nodes[2]["v"].get("location").is_none());
    assert_eq!(aspect(&cx2, "edges")[0]["s"], 1);
    assert_eq!(aspect(&cx2, "edges")[0]["t"], 0);
    assert_eq!(aspect(&cx2, "edges")[0]["v"]["interaction"], "generated-by");
    let located: Value = serde_json::from_slice(&export(&graph, true)).unwrap();
    assert_eq!(
        aspect(&located, "nodes")[2]["v"]["location"],
        "/private/BUILD:1:1"
    );
}

#[test]
fn empty_graph_and_writer_errors() {
    let graph = BazelGraph::default();
    let empty: Value = serde_json::from_slice(&export(&graph, false)).unwrap();
    assert!(aspect(&empty, "nodes").is_empty());
    assert!(aspect(&empty, "edges").is_empty());

    struct FailingWriter;
    impl std::io::Write for FailingWriter {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::other("test writer failure"))
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    assert!(matches!(
        graph.write_cx2(FailingWriter, &Cx2Options::default()),
        Err(bazel_graph::Error::Export(_))
    ));
}
