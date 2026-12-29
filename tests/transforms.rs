use std::collections::{BTreeMap, BTreeSet};

use bazel_graph::{
    transform::{apply, Direction, Transform},
    BazelGraph, EdgeKind, Error, ImportOptions, NodeKind,
};
use prost::Message;
use query_schema::blaze_query::{target::Discriminator, GeneratedFile, QueryResult, Rule, Target};

fn graph(rules: &[(&str, &str, &[&str])], generated: &[(&str, &str)]) -> BazelGraph {
    let rules = rules.iter().map(|(label, class, inputs)| Target {
        r#type: Discriminator::Rule as i32,
        rule: Some(Rule {
            name: (*label).into(),
            rule_class: (*class).into(),
            rule_input: inputs.iter().map(|name| (*name).into()).collect(),
            ..Rule::default()
        }),
        ..Target::default()
    });
    let generated = generated.iter().map(|(label, producer)| Target {
        r#type: Discriminator::GeneratedFile as i32,
        generated_file: Some(GeneratedFile {
            name: (*label).into(),
            generating_rule: (*producer).into(),
            location: None,
        }),
        ..Target::default()
    });
    let query = QueryResult {
        target: rules.chain(generated).collect(),
    };
    BazelGraph::from_proto_bytes(&query.encode_to_vec(), &ImportOptions::default())
        .unwrap()
        .graph
}

fn assert_invariants(graph: &BazelGraph) {
    let mut labels = BTreeSet::new();
    for node in graph.nodes() {
        assert!(labels.insert(node.label.as_ref()));
        assert_eq!(graph.node(&node.label), Some(node));
    }
    let edges: BTreeSet<_> = graph
        .edges()
        .map(|edge| {
            assert!(labels.contains(edge.source.label.as_ref()));
            assert!(labels.contains(edge.target.label.as_ref()));
            (
                edge.source.label.as_ref(),
                edge.target.label.as_ref(),
                edge.edge.kind,
            )
        })
        .collect();
    assert_eq!(graph.node_count(), labels.len());
    assert_eq!(graph.edge_count(), edges.len());
}

#[test]
fn filters_keep_induced_edges_and_isolated_nodes() {
    let original = graph(
        &[
            (
                "//lib:entry",
                "cc_binary",
                &["//lib/sub:middle", "@r//lib:end"],
            ),
            ("//lib/sub:middle", "filegroup", &["//lib:leaf"]),
            ("//lib:leaf", "cc_library", &[]),
            ("//library:unrelated", "cc_library", &[]),
            ("@r//lib:end", "cc_library", &[]),
        ],
        &[("//lib:out", "//lib:entry")],
    );
    let cases = [
        (Transform::ExcludeExternal, 5, 3),
        (Transform::KeepKinds(vec![NodeKind::GeneratedFile]), 1, 0),
        (Transform::ExcludeKinds(vec![NodeKind::GeneratedFile]), 5, 3),
        (
            Transform::KeepRuleClasses(vec!["cc_binary".into(), "cc_library".into()]),
            4,
            1,
        ),
        (
            Transform::ExcludeRuleClasses(vec!["filegroup".into()]),
            5,
            2,
        ),
        (Transform::KeepPackage("//lib".parse().unwrap()), 4, 3),
        (Transform::KeepPackage("@r//lib".parse().unwrap()), 1, 0),
        (Transform::ExcludeByPrefix("//lib".parse().unwrap()), 2, 0),
    ];
    for (transform, nodes, edges) in cases {
        let mut filtered = original.clone();
        apply(&mut filtered, &[transform]).unwrap();
        assert_eq!(
            (filtered.node_count(), filtered.edge_count()),
            (nodes, edges)
        );
        assert_invariants(&filtered);
    }

    let mut copy = original.clone();
    apply(&mut copy, &[]).unwrap();
    assert_eq!((copy.node_count(), copy.edge_count()), (6, 4));
    apply(
        &mut copy,
        &[
            Transform::ExcludeExternal,
            Transform::KeepPackage("//lib".parse().unwrap()),
            Transform::KeepRuleClasses(vec!["cc_binary".into(), "cc_library".into()]),
        ],
    )
    .unwrap();
    assert_eq!((copy.node_count(), copy.edge_count()), (2, 0));
    assert_invariants(&copy);
    assert_eq!(original.node_count(), 6);
}

#[test]
fn traversal_handles_cycles_and_retains_induced_edges() {
    let original = graph(
        &[
            ("//:a", "r", &["//:b", "//:c"]),
            ("//:b", "r", &["//:c", "//:d"]),
            ("//:c", "r", &["//:a"]),
            ("//:d", "r", &[]),
            ("//other:r", "r", &[]),
        ],
        &[],
    );
    for (root, depth, direction, expected) in [
        ("//:a", 0, Direction::Dependencies, (1, 0)),
        ("//:a", 1, Direction::Dependencies, (3, 4)),
        ("//:d", 2, Direction::Dependents, (3, 2)),
        ("//:a", usize::MAX, Direction::Dependencies, (4, 5)),
    ] {
        let mut found = original.clone();
        apply(
            &mut found,
            &[Transform::Traverse {
                root: root.into(),
                depth,
                direction,
            }],
        )
        .unwrap();
        assert_eq!((found.node_count(), found.edge_count()), expected);
        assert!(found.node(root).is_some());
        assert_invariants(&found);
    }
    let mut copy = original;
    assert!(matches!(apply(&mut copy, &[Transform::Traverse {
        root: "//:absent".into(), depth: 0, direction: Direction::Dependencies,
    }]), Err(Error::UnknownRoot(name)) if name == "//:absent"));
    assert_eq!(copy.node_count(), 5);
}

#[test]
fn aggregation_distinguishes_repositories_and_relationship_kinds() {
    let mut graph = graph(
        &[
            (
                "//lib:main",
                "r",
                &[
                    "@repo//lib:external",
                    "@@repo//lib:canonical",
                    "//app:build",
                ],
            ),
            ("//lib:next", "r", &["//lib:main", "//app:build"]),
            ("//app:build", "r", &[]),
            ("@repo//lib:external", "r", &[]),
            ("@@repo//lib:canonical", "r", &[]),
            ("//:root", "r", &[]),
        ],
        &[("//lib:out", "//app:build")],
    );
    apply(&mut graph, &[Transform::GroupByPackage]).unwrap();
    assert_eq!((graph.node_count(), graph.edge_count()), (5, 4));
    let members = graph
        .node("package://lib")
        .unwrap()
        .aggregate
        .as_ref()
        .unwrap();
    assert_eq!(members.member_count, 3);
    assert_eq!(
        members
            .member_sample
            .iter()
            .map(AsRef::as_ref)
            .collect::<Vec<&str>>(),
        ["//lib:main", "//lib:next", "//lib:out"]
    );
    for key in [
        "package://",
        "package://app",
        "package:@repo//lib",
        "package:@@repo//lib",
    ] {
        assert!(graph.node(key).is_some());
    }
    let counts: BTreeMap<_, _> = graph
        .edges()
        .filter(|edge| edge.target.label.as_ref() == "package://app")
        .map(|edge| (edge.edge.kind, edge.edge.original_count))
        .collect();
    assert_eq!(
        counts,
        BTreeMap::from([(EdgeKind::Dependency, 2), (EdgeKind::GeneratedBy, 1)])
    );
    assert_invariants(&graph);
    apply(&mut graph, &[Transform::GroupByPackage]).unwrap();
    assert_eq!((graph.node_count(), graph.edge_count()), (5, 4));
    assert!(matches!(
        apply(&mut graph, &[Transform::TransitiveReduction]),
        Err(Error::UnsupportedReductionEdges)
    ));
    assert_invariants(&graph);
}

#[test]
fn merging_a_prefix_preserves_outside_targets_and_redirects_edges() {
    let mut graph = graph(
        &[
            ("//lib:base", "r", &["//lib/sub:deep", "//library:keep"]),
            ("//lib/sub:deep", "r", &["//library:keep"]),
            (
                "//library:keep",
                "r",
                &[
                    "//lib:base",
                    "//lib/sub:deep",
                    "//library:keep",
                    "@r//lib:ext",
                ],
            ),
            ("@r//lib:ext", "r", &[]),
        ],
        &[("//lib/sub:out", "//library:keep")],
    );
    let prefix = "//lib".parse().unwrap();
    apply(&mut graph, &[Transform::MergeByPrefix(prefix)]).unwrap();
    assert_eq!((graph.node_count(), graph.edge_count()), (3, 5));
    let merged = graph.node("package://lib").unwrap();
    assert_eq!(merged.package, "lib");
    assert_eq!(merged.aggregate.as_ref().unwrap().member_count, 3);
    assert_eq!(graph.node("//library:keep").unwrap().kind, NodeKind::Rule);
    assert!(graph.node("@r//lib:ext").is_some());
    let edges: BTreeMap<_, _> = graph
        .edges()
        .map(|edge| {
            (
                (
                    edge.source.label.as_ref(),
                    edge.target.label.as_ref(),
                    edge.edge.kind,
                ),
                edge.edge.original_count,
            )
        })
        .collect();
    assert_eq!(
        edges[&("package://lib", "//library:keep", EdgeKind::Dependency)],
        2
    );
    assert_eq!(
        edges[&("package://lib", "//library:keep", EdgeKind::GeneratedBy)],
        1
    );
    assert_eq!(
        edges[&("//library:keep", "package://lib", EdgeKind::Dependency)],
        2
    );
    assert_eq!(
        edges[&("//library:keep", "//library:keep", EdgeKind::Dependency)],
        1
    );
    assert_invariants(&graph);

    apply(
        &mut graph,
        &[Transform::ExcludeByPrefix("//lib".parse().unwrap())],
    )
    .unwrap();
    assert!(graph.node("package://lib").is_none());
    assert_eq!((graph.node_count(), graph.edge_count()), (2, 2));
    assert_invariants(&graph);
}

#[test]
fn merging_by_depth_preserves_provenance_from_earlier_merges() {
    let original = graph(
        &[
            ("//a/b/c/d/e:f", "r", &["//a/b:short"]),
            ("//a/b/c/d:g", "r", &["//a/b:short"]),
            ("//a/b/c:h", "r", &["//a/b:short"]),
            ("//a/b:short", "r", &[]),
            ("@r//a/b/c/d:f", "r", &[]),
            ("//:root", "r", &[]),
        ],
        &[],
    );
    let mut direct = original.clone();
    let mut staged = original;
    apply(
        &mut staged,
        &[Transform::MergeByPrefix("//a/b/c/d".parse().unwrap())],
    )
    .unwrap();
    for graph in [&mut direct, &mut staged] {
        apply(graph, &[Transform::MergeByPackageDepth(3)]).unwrap();
        assert_eq!((graph.node_count(), graph.edge_count()), (4, 1));
        let members = graph
            .node("package://a/b/c")
            .unwrap()
            .aggregate
            .as_ref()
            .unwrap();
        assert_eq!(members.member_count, 3);
        assert_eq!(
            members
                .member_sample
                .iter()
                .map(AsRef::as_ref)
                .collect::<Vec<&str>>(),
            ["//a/b/c/d/e:f", "//a/b/c/d:g", "//a/b/c:h"]
        );
        assert!(graph.node("package:@r//a/b/c").is_some());
        assert!(graph.node("package://").is_some());
        let edge = graph.edges().next().unwrap();
        assert_eq!(edge.source.label.as_ref(), "package://a/b/c");
        assert_eq!(edge.target.label.as_ref(), "package://a/b");
        assert_eq!(edge.edge.original_count, 3);
        assert_invariants(graph);
    }

    apply(&mut staged, &[Transform::MergeByPackageDepth(0)]).unwrap();
    assert_eq!((staged.node_count(), staged.edge_count()), (2, 0));
    assert_eq!(
        staged
            .node("package://")
            .unwrap()
            .aggregate
            .as_ref()
            .unwrap()
            .member_count,
        5
    );
    assert!(staged.node("package:@r//").is_some());
    assert_invariants(&staged);
}

#[test]
fn aggregating_a_dag_can_create_a_cycle() {
    let mut graph = graph(
        &[
            ("//a:x", "r", &["//b:y"]),
            ("//a:y", "r", &[]),
            ("//b:x", "r", &["//a:y"]),
            ("//b:y", "r", &[]),
        ],
        &[],
    );
    apply(
        &mut graph,
        &[Transform::TransitiveReduction, Transform::GroupByPackage],
    )
    .unwrap();
    assert_eq!((graph.node_count(), graph.edge_count()), (2, 2));
    assert!(matches!(
        apply(&mut graph, &[Transform::TransitiveReduction]),
        Err(Error::CyclicGraph)
    ));
    assert_eq!(graph.edge_count(), 2);
    assert_invariants(&graph);
}

#[test]
fn reduction_preserves_aggregate_edge_weights() {
    let mut graph = graph(
        &[
            ("//a:x", "r", &["//b:x", "//c:x"]),
            ("//a:y", "r", &["//b:x"]),
            ("//b:x", "r", &["//c:x"]),
            ("//c:x", "r", &[]),
        ],
        &[],
    );
    apply(
        &mut graph,
        &[Transform::GroupByPackage, Transform::TransitiveReduction],
    )
    .unwrap();
    assert_eq!(graph.edge_count(), 2);
    assert_eq!(
        graph
            .edges()
            .find(|edge| edge.source.label.as_ref() == "package://a")
            .unwrap()
            .edge
            .original_count,
        2
    );
    assert_invariants(&graph);
}

#[test]
fn reduction_preserves_reachability_and_is_minimal_on_all_five_node_dags() {
    let labels = ["//:a", "//:b", "//:c", "//:d", "//:e"];
    let possible: Vec<_> = (0..labels.len())
        .flat_map(|i| (i + 1..labels.len()).map(move |j| (i, j)))
        .collect();
    let mut observed = 0;
    for mask in 0..(1 << possible.len()) {
        let mut outgoing = vec![vec![]; labels.len()];
        for (bit, &(i, j)) in possible.iter().enumerate() {
            if mask & (1 << bit) != 0 {
                outgoing[i].push(labels[j]);
            }
        }
        let rules: Vec<_> = labels
            .iter()
            .zip(&outgoing)
            .map(|(&label, inputs)| (label, "r", inputs.as_slice()))
            .collect();
        let mut graph = graph(&rules, &[]);
        let before = closure(&graph, &labels, None);
        let edge_count = graph.edge_count();
        apply(&mut graph, &[Transform::TransitiveReduction]).unwrap();
        observed += edge_count - graph.edge_count();
        assert_eq!(closure(&graph, &labels, None), before, "mask {mask}");
        for edge in graph.edges() {
            assert_ne!(
                closure(
                    &graph,
                    &labels,
                    Some((&edge.source.label, &edge.target.label))
                ),
                before
            );
        }
        assert_invariants(&graph);
    }
    assert!(observed > 0);
}

fn closure(graph: &BazelGraph, labels: &[&str], skip: Option<(&str, &str)>) -> Vec<Vec<bool>> {
    let indices: BTreeMap<_, _> = labels
        .iter()
        .enumerate()
        .map(|(index, &label)| (label, index))
        .collect();
    let mut paths = vec![vec![false; labels.len()]; labels.len()];
    for edge in graph.edges() {
        let pair = (edge.source.label.as_ref(), edge.target.label.as_ref());
        if Some(pair) != skip {
            paths[indices[pair.0]][indices[pair.1]] = true;
        }
    }
    for k in 0..labels.len() {
        for i in 0..labels.len() {
            for j in 0..labels.len() {
                paths[i][j] |= paths[i][k] && paths[k][j];
            }
        }
    }
    paths
}
