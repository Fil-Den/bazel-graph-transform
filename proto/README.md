# Bazel query schema provenance

The files under `src/main/protobuf` are unmodified from the Bazel **9.4.0** release.
`build.proto` defines `blaze_query.QueryResult` and imports `stardoc_output.proto`,
which has no imports. Both are distributed under the Apache 2.0 license in this
directory.

- [Bazel 9.4.0 build.proto](https://github.com/bazelbuild/bazel/blob/9.4.0/src/main/protobuf/build.proto)
- [Bazel 9.4.0 stardoc_output.proto](https://github.com/bazelbuild/bazel/blob/9.4.0/src/main/protobuf/stardoc_output.proto)
- [Bazel 9.4.0 LICENSE](https://github.com/bazelbuild/bazel/blob/9.4.0/LICENSE)
