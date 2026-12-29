use std::{collections::BTreeSet, path::PathBuf};

use bazel_graph::{BazelGraph, EdgeKind, Error, ImportOptions, Label, MissingTargets, NodeKind};
use prost::Message;
use query_schema::blaze_query::{
    target::Discriminator, EnvironmentGroup, GeneratedFile, PackageGroup, QueryResult, Rule,
    SourceFile, Target,
};
use runfiles::Runfiles;

fn rule(name: &str, inputs: &[&str]) -> Target {
    Target {
        r#type: Discriminator::Rule as i32,
        rule: Some(Rule {
            name: name.into(),
            rule_class: "test_rule".into(),
            rule_input: inputs.iter().map(|value| (*value).into()).collect(),
            rule_output: vec!["//:generated".into()],
            location: Some("/private/BUILD:1:1".into()),
            ..Rule::default()
        }),
        ..Target::default()
    }
}

fn generated(name: &str, generating_rule: &str) -> Target {
    Target {
        r#type: Discriminator::GeneratedFile as i32,
        generated_file: Some(GeneratedFile {
            name: name.into(),
            generating_rule: generating_rule.into(),
            location: Some("BUILD:1:1".into()),
        }),
        ..Target::default()
    }
}

fn bytes(targets: Vec<Target>) -> Vec<u8> {
    QueryResult { target: targets }.encode_to_vec()
}

fn fixture(name: &str) -> PathBuf {
    Runfiles::create()
        .unwrap()
        .rlocation(format!("_main/tests/fixtures/{name}"))
        .unwrap()
}

#[test]
fn empty_and_all_target_kinds() {
    let empty = BazelGraph::from_proto_bytes(&[], &ImportOptions::default()).unwrap();
    assert_eq!((empty.graph.node_count(), empty.graph.edge_count()), (0, 0));
    let isolated =
        BazelGraph::from_proto_bytes(&bytes(vec![rule("//:r", &[])]), &ImportOptions::default())
            .unwrap();
    assert_eq!(
        (isolated.graph.node_count(), isolated.graph.edge_count()),
        (1, 0)
    );

    let source = Target {
        r#type: Discriminator::SourceFile as i32,
        source_file: Some(SourceFile {
            name: "//:data".into(),
            ..SourceFile::default()
        }),
        ..Target::default()
    };
    let package_group = Target {
        r#type: Discriminator::PackageGroup as i32,
        package_group: Some(PackageGroup {
            name: "//:group".into(),
            ..PackageGroup::default()
        }),
        ..Target::default()
    };
    let environment_group = Target {
        r#type: Discriminator::EnvironmentGroup as i32,
        environment_group: Some(EnvironmentGroup {
            name: "//:env".into(),
            ..EnvironmentGroup::default()
        }),
        ..Target::default()
    };
    let report = BazelGraph::from_proto_bytes(
        &bytes(vec![
            generated("//:generated", "//:r"),
            source,
            package_group,
            environment_group,
            rule("//:r", &["//:data", "//:data"]),
        ]),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(report.graph.node_count(), 5);
    for (name, kind) in [
        ("//:generated", NodeKind::GeneratedFile),
        ("//:data", NodeKind::SourceFile),
        ("//:group", NodeKind::PackageGroup),
        ("//:env", NodeKind::EnvironmentGroup),
        ("//:r", NodeKind::Rule),
    ] {
        assert_eq!(report.graph.node(name).unwrap().kind, kind);
    }
    assert_eq!(
        report.graph.node("//:r").unwrap().rule_class.as_deref(),
        Some("test_rule")
    );
    assert_eq!(
        report.graph.node("//:r").unwrap().location.as_deref(),
        Some("/private/BUILD:1:1")
    );
    assert_eq!(
        edges(&report.graph),
        BTreeSet::from([
            ("//:generated", "//:r", EdgeKind::GeneratedBy),
            ("//:r", "//:data", EdgeKind::Dependency),
        ])
    );
    assert_eq!(report.graph.edge_count(), 2);
    assert_eq!(report.missing_reference_count, 0);
}

#[test]
fn malformed_targets_are_typed_errors() {
    let options = ImportOptions::default();
    let decode = |targets| BazelGraph::from_proto_bytes(&bytes(targets), &options);
    let valid = rule("//:r", &[]);
    let mut truncated = bytes(vec![valid.clone()]);
    truncated.pop();
    assert!(matches!(
        BazelGraph::from_proto_bytes(&truncated, &options),
        Err(Error::Decode(_))
    ));
    assert!(
        matches!(decode(vec![valid.clone(), valid.clone()]), Err(Error::DuplicateTarget(label)) if label == "//:r")
    );
    let mut wrong = valid.clone();
    wrong.r#type = Discriminator::SourceFile as i32;
    assert!(matches!(
        decode(vec![wrong]),
        Err(Error::InvalidTargetPayload { index: 0, .. })
    ));
    let mut extra = valid.clone();
    extra.source_file = Some(SourceFile::default());
    assert!(matches!(
        decode(vec![extra]),
        Err(Error::InvalidTargetPayload { index: 0, .. })
    ));
    let mut unknown = valid.clone();
    unknown.r#type = 99;
    assert!(matches!(
        decode(vec![unknown]),
        Err(Error::UnknownDiscriminator {
            index: 0,
            value: 99
        })
    ));
    let mut no_class = valid.clone();
    no_class.rule.as_mut().unwrap().rule_class.clear();
    assert!(matches!(
        decode(vec![no_class]),
        Err(Error::InvalidTargetField {
            field: "rule.rule_class",
            ..
        })
    ));
    assert!(matches!(
        decode(vec![generated("//:f", "")]),
        Err(Error::InvalidTargetField {
            field: "generated_file.generating_rule",
            ..
        })
    ));
    assert!(matches!(
        decode(vec![generated("//:f", "//:g"), generated("//:g", "//:r")]),
        Err(Error::InvalidProducer { .. })
    ));

    // The test input represents a Target with its Rule payload but no discriminator.
    let mut wire = bytes(vec![valid]);
    assert_eq!(&wire[..4], &[0x0a, wire[1], 0x08, 0x01]);
    wire.drain(2..4);
    wire[1] -= 2;
    assert!(matches!(
        BazelGraph::from_proto_bytes(&wire, &options),
        Err(Error::MissingDiscriminator { index: 0 })
    ));
}

#[test]
fn missing_references_are_deduplicated_and_bounded() {
    let names = (0..20)
        .rev()
        .map(|id| format!("@@vendor+//:{id:02}"))
        .collect::<Vec<_>>();
    let mut inputs: Vec<_> = names.iter().map(String::as_str).collect();
    inputs.push(&names[0]);
    inputs.push("//:f");
    let targets = vec![rule("//:r", &inputs), generated("//:f", "@@vendor+//:00")];
    let input = bytes(targets);
    let skip = BazelGraph::from_proto_bytes(&input, &ImportOptions::default()).unwrap();
    assert_eq!((skip.graph.node_count(), skip.graph.edge_count()), (2, 1));
    assert_eq!(skip.missing_reference_count, 21);
    assert_eq!(skip.missing_reference_sample.len(), 8);
    assert_eq!(skip.missing_reference_sample[0].source, "//:f");
    assert_eq!(skip.missing_reference_sample[0].kind, EdgeKind::GeneratedBy);
    assert_eq!(skip.missing_reference_sample[1].target, "@@vendor+//:00");
    let placeholders = BazelGraph::from_proto_bytes(
        &input,
        &ImportOptions {
            missing_targets: MissingTargets::Placeholder,
        },
    )
    .unwrap();
    assert_eq!(
        (
            placeholders.graph.node_count(),
            placeholders.graph.edge_count()
        ),
        (22, 22)
    );
    assert_eq!(placeholders.missing_reference_count, 21);
    assert_eq!(
        placeholders.missing_reference_sample,
        skip.missing_reference_sample
    );
    let missing = placeholders.graph.node("@@vendor+//:00").unwrap();
    assert_eq!(missing.kind, NodeKind::MissingTarget);
    assert_eq!(missing.repository.as_deref(), Some("@@vendor+"));
    assert!(matches!(
        BazelGraph::from_proto_bytes(&input, &ImportOptions { missing_targets: MissingTargets::Error }),
        Err(Error::MissingTarget { source_label, target }) if source_label == "//:r" && target == "@@vendor+//:19"
    ));
}

#[test]
fn labels_preserve_repository_spellings_and_root_packages() {
    for (name, repository, package, target) in [
        ("//:root", None, "", "root"),
        ("@@//:root", None, "", "root"),
        ("@ext//:root", Some("@ext"), "", "root"),
        (
            "@@ext+//pkg/sub:file.cc",
            Some("@@ext+"),
            "pkg/sub",
            "file.cc",
        ),
        ("@ext", Some("@ext"), "", "ext"),
        ("//pkg/sub", None, "pkg/sub", "sub"),
        ("//pkg:foo,bar", None, "pkg", "foo,bar"),
    ] {
        assert_eq!(
            Label::parse(name).unwrap(),
            Label {
                repository,
                package,
                target
            }
        );
    }
    for value in [
        "relative",
        "//",
        "//pkg:foo:bar",
        "//pkg/..:x",
        "//pkg:/bad",
        "//pkg:a/../b",
        "@a!//:b",
    ] {
        assert!(Label::parse(value).is_err(), "{value}");
    }
    let report = BazelGraph::from_proto_bytes(
        &bytes(vec![
            rule("//:root", &[]),
            rule("@@//:root", &[]),
            rule("@ext//:root", &[]),
            rule("@@ext//:root", &[]),
        ]),
        &ImportOptions::default(),
    )
    .unwrap();
    assert_eq!(report.graph.node_count(), 4);
}

fn edges(graph: &BazelGraph) -> BTreeSet<(&str, &str, EdgeKind)> {
    graph
        .edges()
        .map(|edge| {
            (
                edge.source.label.as_ref(),
                edge.target.label.as_ref(),
                edge.edge.kind,
            )
        })
        .collect()
}

#[test]
fn real_query_preserves_returned_labels_and_input_relationships() {
    use EdgeKind::{Dependency, GeneratedBy};
    let options = ImportOptions::default();
    let full = BazelGraph::from_proto_file(fixture("full.pb"), &options).unwrap();
    let labels: BTreeSet<_> = full.graph.nodes().map(|node| node.label.as_ref()).collect();
    assert_eq!(
        labels,
        BTreeSet::from([
            "//app:build_info",
            "//app:build_info.h",
            "//app:main",
            "//app:main.cc",
            "//lib:core",
            "//lib:core.cc",
            "//lib:feature",
            "//lib:feature.cc",
            "//lib:friends",
            "@rules_cc//:link_extra_lib",
            "@rules_cc//:link_extra_libs",
            "@vendor//:helper",
            "@vendor//:helper.cc",
        ])
    );
    assert_eq!(
        edges(&full.graph),
        BTreeSet::from([
            ("//app:build_info.h", "//app:build_info", GeneratedBy),
            ("//app:main", "//app:build_info.h", Dependency),
            ("//app:main", "//app:main.cc", Dependency),
            ("//app:main", "//lib:core", Dependency),
            ("//app:main", "//lib:feature", Dependency),
            ("//app:main", "@rules_cc//:link_extra_lib", Dependency),
            ("//app:main", "@vendor//:helper", Dependency),
            ("//lib:core", "//lib:core.cc", Dependency),
            ("//lib:feature", "//lib:core", Dependency),
            ("//lib:feature", "//lib:feature.cc", Dependency),
            (
                "@rules_cc//:link_extra_lib",
                "@rules_cc//:link_extra_libs",
                Dependency
            ),
            ("@vendor//:helper", "@vendor//:helper.cc", Dependency),
        ])
    );
    assert_eq!(
        full.graph.node("//lib:friends").unwrap().kind,
        NodeKind::PackageGroup
    );
    assert_eq!(full.missing_reference_count, 0);

    let filtered = BazelGraph::from_proto_file(fixture("filtered.pb"), &options).unwrap();
    assert_eq!(filtered.graph.node_count(), 5);
    assert_eq!(
        edges(&filtered.graph),
        BTreeSet::from([
            ("//app:main", "//lib:core", Dependency),
            ("//app:main", "//lib:feature", Dependency),
            ("//app:main", "@rules_cc//:link_extra_lib", Dependency),
            ("//app:main", "@vendor//:helper", Dependency),
            ("//lib:feature", "//lib:core", Dependency),
        ])
    );
    assert_eq!(filtered.missing_reference_count, 6);
    assert!(filtered.graph.node("//app:build_info.h").is_none());

    let without_inputs =
        BazelGraph::from_proto_file(fixture("no-rule-inputs.pb"), &options).unwrap();
    assert_eq!(without_inputs.graph.node_count(), full.graph.node_count());
    assert_eq!(
        edges(&without_inputs.graph),
        BTreeSet::from([("//app:build_info.h", "//app:build_info", GeneratedBy),])
    );
}
