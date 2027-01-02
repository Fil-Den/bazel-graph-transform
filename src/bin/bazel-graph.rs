use std::{
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    process::ExitCode,
};

use bazel_graph::{
    transform::{self, Direction, Transform},
    BazelGraph, CosmographOptions, Cx2Options, ImportOptions, Label, MissingTargets, NodeKind,
};
use clap::{Parser, Subcommand, ValueEnum};
use tempfile::NamedTempFile;

#[derive(Parser)]
#[command(
    version,
    about = "Convert an unconfigured Bazel query graph to Cytoscape CX2 or Cosmograph CSV"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Read binary output from bazel query --output=proto and export the graph
    Convert(Convert),
}

const CONVERT_HELP: &str = "\
Transform specifications (repeat --transform to apply them in order)
  exclude-external
  keep-kinds=rule,generated-file
  exclude-kinds=source-file,missing-target
  keep-rule-classes=cc_binary,cc_library
  exclude-rule-classes=genrule
  keep-package=//lib
  exclude-by-prefix=//vendor
  merge-by-prefix=//lib
  merge-by-package-depth=3
  deps=//app:main,5
  rdeps=//lib:core,5
  group-by-package
  transitive-reduction

Available kinds
  rule, source-file, generated-file, package-group, environment-group,
  missing-target, aggregate

Example
  bazel query 'deps(//app:main)' --output=proto | bazel-graph convert - --output app.cx2";

#[derive(clap::Args)]
#[command(after_help = CONVERT_HELP)]
struct Convert {
    /// Bazel QueryResult file. Use - for stdin.
    input: PathBuf,
    /// Output format.
    #[arg(long, value_enum, default_value_t = Format::Cx2)]
    format: Format,
    /// CX2 file (- for stdout) or new directory for Cosmograph points.csv and links.csv.
    #[arg(short, long)]
    output: PathBuf,
    /// Apply a transformation. Repeat to apply several in order. Defaults to no transforms.
    #[arg(long, value_name = "SPEC")]
    transform: Vec<TransformSpec>,
    /// How to handle references outside the query result.
    #[arg(long, value_enum, default_value_t = CliMissingTargets::Skip)]
    missing_targets: CliMissingTargets,
    /// Export source locations, which can include absolute paths.
    #[arg(long)]
    include_locations: bool,
    /// Print graph and missing-reference counts to stderr.
    #[arg(long)]
    stats: bool,
}

#[derive(Clone, Copy, ValueEnum)]
enum Format {
    Cx2,
    Cosmograph,
}

#[derive(Clone, Copy, ValueEnum)]
enum CliMissingTargets {
    Skip,
    Placeholder,
    Error,
}

impl From<CliMissingTargets> for MissingTargets {
    fn from(value: CliMissingTargets) -> Self {
        match value {
            CliMissingTargets::Skip => Self::Skip,
            CliMissingTargets::Placeholder => Self::Placeholder,
            CliMissingTargets::Error => Self::Error,
        }
    }
}

fn main() -> ExitCode {
    let Cli {
        command: Command::Convert(args),
    } = Cli::parse();
    match convert(args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("bazel-graph: {error}");
            ExitCode::FAILURE
        }
    }
}

fn convert(args: Convert) -> Result<(), Box<dyn std::error::Error>> {
    let stream = Path::new("-");
    if matches!(args.format, Format::Cosmograph) && args.output == stream {
        return Err("Cosmograph requires an output directory for points.csv and links.csv".into());
    }
    if args.input != stream && args.output != stream {
        reject_same_file(&args.input, &args.output)?;
    }
    let import = ImportOptions {
        missing_targets: args.missing_targets.into(),
    };
    let report = if args.input == stream {
        let mut bytes = Vec::new();
        io::stdin()
            .lock()
            .read_to_end(&mut bytes)
            .map_err(|error| {
                io::Error::new(error.kind(), format!("could not read stdin: {error}"))
            })?;
        BazelGraph::from_proto_bytes(&bytes, &import)?
    } else {
        BazelGraph::from_proto_file(&args.input, &import)?
    };
    let mut graph = report.graph;
    if args.stats {
        eprintln!(
            "import: {} nodes, {} edges, {} missing references",
            graph.node_count(),
            graph.edge_count(),
            report.missing_reference_count,
        );
        for reference in report.missing_reference_sample {
            eprintln!(
                "  {} -> {} ({})",
                reference.source,
                reference.target,
                reference.kind.as_str()
            );
        }
    }
    for spec in args.transform {
        let before = (graph.node_count(), graph.edge_count());
        transform::apply(&mut graph, &[spec.transform])
            .map_err(|error| format!("transform {:?}: {error}", spec.text))?;
        if args.stats {
            eprintln!(
                "{}: {} nodes, {} edges -> {} nodes, {} edges",
                spec.text,
                before.0,
                before.1,
                graph.node_count(),
                graph.edge_count(),
            );
        }
    }
    let include_locations = args.include_locations;
    match args.format {
        Format::Cx2 => {
            let options = Cx2Options { include_locations };
            if args.output == stream {
                let mut stdout = BufWriter::new(io::stdout().lock());
                graph.write_cx2(&mut stdout, &options)?;
                stdout.flush()?;
            } else {
                write_cx2_file(&args.output, &graph, &options)
                    .map_err(|error| format!("could not write {:?}: {error}", args.output))?;
            }
        }
        Format::Cosmograph => {
            let options = CosmographOptions { include_locations };
            write_cosmograph_dir(&args.output, &graph, &options)
                .map_err(|error| format!("could not write {:?}: {error}", args.output))?;
        }
    }
    Ok(())
}

#[derive(Clone)]
struct TransformSpec {
    text: String,
    transform: Transform,
}

impl std::str::FromStr for TransformSpec {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let transform = match text.split_once('=') {
            None => match text {
                "exclude-external" => Transform::ExcludeExternal,
                "group-by-package" => Transform::GroupByPackage,
                "transitive-reduction" => Transform::TransitiveReduction,
                _ => {
                    return Err(format!(
                        "unknown or incomplete transform {text:?}; see convert --help"
                    ))
                }
            },
            Some((name, value)) => match name {
                "keep-kinds" => Transform::KeepKinds(parse_list(value, parse_kind)?),
                "exclude-kinds" => Transform::ExcludeKinds(parse_list(value, parse_kind)?),
                "keep-rule-classes" => {
                    Transform::KeepRuleClasses(parse_list(value, |class| Ok(class.to_owned()))?)
                }
                "exclude-rule-classes" => {
                    Transform::ExcludeRuleClasses(parse_list(value, |class| Ok(class.to_owned()))?)
                }
                "keep-package" => Transform::KeepPackage(
                    value
                        .parse()
                        .map_err(|error: bazel_graph::Error| error.to_string())?,
                ),
                "exclude-by-prefix" => Transform::ExcludeByPrefix(
                    value
                        .parse()
                        .map_err(|error: bazel_graph::Error| error.to_string())?,
                ),
                "merge-by-prefix" => Transform::MergeByPrefix(
                    value
                        .parse()
                        .map_err(|error: bazel_graph::Error| error.to_string())?,
                ),
                "merge-by-package-depth" => Transform::MergeByPackageDepth(
                    value
                        .parse()
                        .map_err(|_| "package depth must be a nonnegative integer".to_owned())?,
                ),
                "deps" => parse_traversal(value, Direction::Dependencies)?,
                "rdeps" => parse_traversal(value, Direction::Dependents)?,
                _ => return Err(format!("unknown transform {name:?}; see convert --help")),
            },
        };
        Ok(Self {
            text: text.to_owned(),
            transform,
        })
    }
}

fn parse_list<T>(value: &str, parse: impl Fn(&str) -> Result<T, String>) -> Result<Vec<T>, String> {
    value
        .split(',')
        .map(|item| {
            let item = item.trim();
            if item.is_empty() {
                Err("expected a nonempty comma-separated list".into())
            } else {
                parse(item)
            }
        })
        .collect()
}

fn parse_kind(value: &str) -> Result<NodeKind, String> {
    use NodeKind::*;
    [
        Rule,
        SourceFile,
        GeneratedFile,
        PackageGroup,
        EnvironmentGroup,
        MissingTarget,
        Aggregate,
    ]
    .into_iter()
    .find(|kind| kind.as_str() == value)
    .ok_or_else(|| format!("unknown node kind {value:?}; see convert --help"))
}

fn parse_traversal(value: &str, direction: Direction) -> Result<Transform, String> {
    let (root, depth) = value.rsplit_once(',').ok_or_else(|| {
        "expected an absolute target label and depth, e.g. //app:main,5".to_owned()
    })?;
    Label::parse(root).map_err(|error| error.to_string())?;
    let depth = depth
        .parse::<usize>()
        .map_err(|_| "depth must be a nonnegative integer".to_owned())?;
    Ok(Transform::Traverse {
        root: root.to_owned(),
        depth,
        direction,
    })
}

fn reject_same_file(input: &Path, output: &Path) -> io::Result<()> {
    let reject = || {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "input and output refer to the same file",
        )
    };
    if input == output {
        return Err(reject());
    }
    let Ok(input) = fs::canonicalize(input) else {
        return Ok(());
    };
    let Ok(output) = fs::canonicalize(output) else {
        return Ok(());
    };
    if input == output {
        return Err(reject());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let input = fs::metadata(input)?;
        let output = fs::metadata(output)?;
        if (input.dev(), input.ino()) == (output.dev(), output.ino()) {
            return Err(reject());
        }
    }
    Ok(())
}

fn write_cx2_file(
    path: &Path,
    graph: &BazelGraph,
    options: &Cx2Options,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut temporary = NamedTempFile::new_in(output_parent(path))?;
    let mut buffer = BufWriter::new(temporary.as_file_mut());
    graph.write_cx2(&mut buffer, options)?;
    buffer.flush()?;
    drop(buffer);
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn output_parent(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
}

fn write_cosmograph_dir(
    path: &Path,
    graph: &BazelGraph,
    options: &CosmographOptions,
) -> io::Result<()> {
    if path.try_exists()? {
        return Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "choose a new directory for Cosmograph output",
        ));
    }
    let temporary = tempfile::tempdir_in(output_parent(path))?;
    {
        let mut points = BufWriter::new(fs::File::create(temporary.path().join("points.csv"))?);
        let mut links = BufWriter::new(fs::File::create(temporary.path().join("links.csv"))?);
        graph.write_cosmograph(&mut points, &mut links, options)?;
        points.flush()?;
        links.flush()?;
    }
    fs::rename(temporary.path(), path)
}
