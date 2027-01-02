use std::{
    fs,
    io::Write as _,
    path::PathBuf,
    process::{Command, Stdio},
};

use runfiles::Runfiles;

fn cli() -> Command {
    let executable = Runfiles::create()
        .unwrap()
        .rlocation(std::env::var_os("BAZEL_GRAPH_BIN").unwrap())
        .unwrap();
    Command::new(executable)
}

fn fixture(name: &str) -> PathBuf {
    Runfiles::create()
        .unwrap()
        .rlocation(format!("_main/tests/fixtures/{name}"))
        .unwrap()
}

#[test]
fn help_and_version_work_without_bazel() {
    for args in [
        ["--help"].as_slice(),
        &["convert", "--help"],
        &["--version"],
    ] {
        let output = cli().env_remove("PATH").args(args).output().unwrap();
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
    }
}

#[test]
fn files_and_pipes_produce_identical_cx2_with_stats_on_stderr() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("graph.cx2");
    let fixture = fixture("full.pb");
    let output = cli()
        .arg("convert")
        .arg(&fixture)
        .arg("--output")
        .arg(&path)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let file = fs::read(path).unwrap();

    let mut child = cli()
        .args(["convert", "-", "--output", "-", "--stats"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&fs::read(fixture).unwrap())
        .unwrap();
    let piped = child.wait_with_output().unwrap();
    assert!(
        piped.status.success(),
        "{}",
        String::from_utf8_lossy(&piped.stderr)
    );
    assert_eq!(piped.stdout, file);
    let cx2: serde_json::Value = serde_json::from_slice(&piped.stdout).unwrap();
    assert_eq!(cx2[0]["CXVersion"], "2.0");
    assert!(String::from_utf8_lossy(&piped.stderr).contains("missing references"));
}

#[test]
fn invalid_inputs_and_output_paths_keep_existing_files() {
    let directory = tempfile::tempdir().unwrap();
    let input = directory.path().join("bad.pb");
    let output = directory.path().join("existing.cx2");
    fs::write(&input, b"\x0a\x7f").unwrap();
    fs::write(&output, "original").unwrap();
    let failure = cli()
        .arg("convert")
        .arg(&input)
        .arg("--output")
        .arg(&output)
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("protobuf"));
    assert_eq!(fs::read_to_string(&output).unwrap(), "original");

    let input = directory.path().join("same.pb");
    fs::copy(fixture("full.pb"), &input).unwrap();
    let same_file = cli()
        .arg("convert")
        .arg(&input)
        .arg("--output")
        .arg(&input)
        .output()
        .unwrap();
    assert!(!same_file.status.success());
    assert!(String::from_utf8_lossy(&same_file.stderr).contains("same file"));
    assert_eq!(
        fs::read(&input).unwrap(),
        fs::read(fixture("full.pb")).unwrap()
    );

    let bad_path = cli()
        .arg("convert")
        .arg(&input)
        .arg("--output")
        .arg(directory.path().join("missing/graph.cx2"))
        .output()
        .unwrap();
    assert!(!bad_path.status.success());
    assert!(String::from_utf8_lossy(&bad_path.stderr).contains("could not write"));

    let invalid_flag = cli()
        .args(["convert", "-", "--output", "-", "--invalid"])
        .output()
        .unwrap();
    assert!(!invalid_flag.status.success());
}

#[test]
fn repeatable_transforms_run_in_argument_order_and_report_each_step() {
    let run = |first, second| {
        let out = cli()
            .arg("convert")
            .arg(fixture("full.pb"))
            .args([
                "--output",
                "-",
                "--stats",
                "--transform",
                first,
                "--transform",
                second,
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let cx2: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        let nodes = cx2
            .as_array()
            .unwrap()
            .iter()
            .find_map(|block| block.get("nodes"))
            .unwrap();
        (
            nodes.as_array().unwrap().len(),
            String::from_utf8(out.stderr).unwrap(),
        )
    };
    let (nodes, stats) = run("keep-rule-classes=cc_binary,cc_library", "group-by-package");
    assert_eq!(nodes, 4);
    assert!(stats.contains(
        "keep-rule-classes=cc_binary,cc_library: 13 nodes, 12 edges -> 5 nodes, 5 edges"
    ));
    assert!(stats.contains("group-by-package: 5 nodes, 5 edges -> 4 nodes, 3 edges"));

    let (nodes, stats) = run("group-by-package", "keep-rule-classes=cc_binary,cc_library");
    assert_eq!(nodes, 0);
    assert!(stats.find("group-by-package").unwrap() < stats.find("keep-rule-classes").unwrap());

    let (nodes, _) = run("merge-by-prefix=//lib", "merge-by-package-depth=3");
    assert_eq!(nodes, 4);
    let (nodes, _) = run("merge-by-package-depth=3", "exclude-by-prefix=//lib");
    assert_eq!(nodes, 3);
}

#[test]
fn invalid_transforms_and_missing_targets_leave_output_in_place() {
    let directory = tempfile::tempdir().unwrap();
    let output = directory.path().join("existing.cx2");
    fs::write(&output, "original").unwrap();
    for (spec, message) in [
        ("keep-kinds=rule,", "nonempty"),
        ("exclude-kinds=invalid", "unknown node kind"),
        ("keep-rule-classes=", "nonempty"),
        ("keep-package=//lib:core", "invalid Bazel package"),
        ("merge-by-prefix=//lib:core", "invalid Bazel package"),
        ("exclude-by-prefix=", "invalid Bazel package"),
        ("merge-by-package-depth=-1", "nonnegative integer"),
        ("deps=//app:main,-1", "nonnegative integer"),
        ("deps=app:main,0", "invalid Bazel label"),
        ("deps=//app:absent,0", "absent from the graph"),
        ("transitive-reduction", "requires dependency edges only"),
    ] {
        let failure = cli()
            .arg("convert")
            .arg(fixture("full.pb"))
            .arg("--output")
            .arg(&output)
            .args(["--transform", spec])
            .output()
            .unwrap();
        assert!(!failure.status.success(), "{spec}");
        let stderr = String::from_utf8_lossy(&failure.stderr);
        assert!(stderr.contains(message), "{spec}: {stderr}");
        assert_eq!(fs::read_to_string(&output).unwrap(), "original");
    }
    let failure = cli()
        .arg("convert")
        .arg(fixture("filtered.pb"))
        .arg("--output")
        .arg(&output)
        .args(["--missing-targets", "error"])
        .output()
        .unwrap();
    assert!(!failure.status.success());
    assert!(String::from_utf8_lossy(&failure.stderr).contains("references absent target"));
    assert_eq!(fs::read_to_string(&output).unwrap(), "original");
}

#[test]
fn cosmograph_exports_transformed_tables_to_a_new_directory() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("graph");
    let run = |output: &std::path::Path| {
        cli()
            .arg("convert")
            .arg(fixture("full.pb"))
            .args([
                "--format",
                "cosmograph",
                "--transform",
                "keep-rule-classes=cc_binary,cc_library",
                "--transform",
                "group-by-package",
                "--output",
            ])
            .arg(output)
            .output()
            .unwrap()
    };
    let output = run(&path);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let points = fs::read_to_string(path.join("points.csv")).unwrap();
    let links = fs::read_to_string(path.join("links.csv")).unwrap();
    assert_eq!(points.lines().count(), 5);
    assert!(points
        .contains("//lib,aggregate,,,lib,false,2,\"[\"\"//lib:core\"\",\"\"//lib:feature\"\"]\""));
    assert_eq!(links.lines().count(), 4);
    assert!(links.contains("//app,//lib,dependency,2\n"));

    fs::write(path.join("points.csv"), "original").unwrap();
    assert!(!run(&path).status.success());
    assert_eq!(
        fs::read_to_string(path.join("points.csv")).unwrap(),
        "original"
    );
    let stdout = run(std::path::Path::new("-"));
    assert!(!stdout.status.success());
    assert!(String::from_utf8_lossy(&stdout.stderr).contains("output directory"));
}
