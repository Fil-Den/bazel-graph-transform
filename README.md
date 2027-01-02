# Bazel graph transformer

> This project contains AI-generated code and is not production-ready.
> It is intended solely as an example for an upcoming article (link to be added later).

`bazel-graph` converts binary, unconfigured Bazel query results to Cytoscape CX2
(default) or [Cosmograph](https://cosmograph.app/) CSV.
The Rust library exposes the directed graph and the same transformations used by
the standalone CLI.

## Build and install

Build the Rust library with `//:bazel_graph_lib` and the `bazel-graph`
executable with `//:bazel_graph_cli`.

```bash
bazel build //:bazel_graph_lib //:bazel_graph_cli
bazel build //...
bazel test //...
bazel build --config=lint //...
bazel run //:bazel_graph_cli -- --help

bazel build -c opt //:bazel_graph_cli
export PATH="$PWD/bazel-bin:$PATH"
bazel-graph --version
```

`bazel cquery -c opt //:bazel_graph_cli --output=files` to locate the binary.

The lint configuration runs Clippy with warnings as errors and checks formatting with
the pinned Rustfmt. To repin after editing dependency specs in `MODULE.bazel`, run:

```bash
bazel build --repo_env=CARGO_BAZEL_REPIN=true //:bazel_graph_lib //:bazel_graph_cli
```

Commit `MODULE.bazel.lock`, `Cargo.Bazel.lock` and `crate-universe.lock.json`
alongside dependency changes. [Crate Universe for Bzlmod](https://bazelbuild.github.io/rules_rust/crate_universe_bzlmod.html)

## Export to Cosmograph

Choose a new output directory so the CLI can publish both CSV files together.
For example, from a Bazel workspace with a target named `//app:main`, run

```bash
bazel query 'deps(//app:main)' --output=proto | \
  bazel-graph convert - --format cosmograph --output app-graph
```

In Cosmograph, load `app-graph/points.csv` as points and `app-graph/links.csv`
as links. Select `id` as the point identifier and `source` and `target` as the
link endpoints. The IDs are Bazel labels, including repository qualifiers.

- Points include isolated targets, kind, rule class, repository, package and
  external status. Aggregates include a member count and a JSON array of
  sample labels. Add `--include-locations` to include source locations, which
  can expose absolute paths.
- Links run from a target to its dependency or from a generated file to its
  generating rule. Use `kind` to distinguish these relationships and
  `original_count` to weight links after grouping.

The Rust API accepts two writers via
`graph.write_cosmograph(points, links, &CosmographOptions::default())`.

## Transformations

The CLI applies `--transform` arguments in the given order. With no arguments
it exports the imported graph. On the library side, `transform::apply` mutates
the graph in place. Clone first if you need the original. If a later step fails,
earlier successful steps remain applied to the library graph. The CLI only
publishes the output after the entire conversion succeeds.

| Specification | Effect |
| --- | --- |
| `exclude-external` | Keep main-repository nodes. |
| `keep-kinds=rule,generated-file` | Keep the listed kinds. |
| `exclude-kinds=source-file,missing-target` | Remove the listed kinds. |
| `keep-rule-classes=cc_binary,cc_library` | Keep rules of the listed classes. |
| `exclude-rule-classes=genrule` | Remove rules of the listed classes. |
| `keep-package=//lib` | Keep this package and its descendants in the specified repository. `//lib` matches `//lib/sub`. |
| `exclude-by-prefix=//vendor` | Remove this package and its descendants in the specified repository. |
| `merge-by-prefix=//lib` | Merge this package and its descendants into `//lib`. Targets outside the subtree keep their identities. |
| `merge-by-package-depth=3` | Group by repository and the first three package segments. For example, `//a/b/c/d/e:f` becomes `//a/b/c`. Shorter package paths use their full path. Depth zero groups by repository. |
| `deps=//app:main,5` | Follow outgoing edges up to the specified depth from the exact root label. |
| `rdeps=//lib:core,5` | Follow incoming edges up to the specified depth from the exact root label. |
| `group-by-package` | Group by repository and package. For example, `//lib:core` becomes `//lib` and `@repo//lib:core` becomes `@repo//lib`. |
| `transitive-reduction` | Remove redundant direct edges from a dependency-only DAG. |

Filters and traversals keep the induced subgraph, including isolated matching
nodes and all edges between retained nodes. Removing a node removes its incident
edges without reconnecting through it. Traversal uses breadth-first search,
visits each reached node once, and accepts cycles. Depth zero keeps only the
root, along with any self-edge on that root.

Package prefixes match whole path segments within one repository. For example,
`//lib` matches `//lib/sub`, and `@repo//lib` selects the subtree in `@repo`.

Package aggregation drops edges within each group. It records counts and up to
eight sorted original member labels per group. Edges between resulting nodes
are combined by direction and kind and retain their original counts. A package
graph can be cyclic even when the target graph was acyclic. Filter rule classes
before grouping when those classes determine which targets should contribute.

Transitive reduction rejects cycles and any graph containing a generated-by
edge. It preserves reachability and the original weights of retained edges. It
can remove a direct dependency declaration from the visualization. Bazel
still reads the direct dependency declarations from BUILD files during analysis.
