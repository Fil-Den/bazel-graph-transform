#!/usr/bin/env bash
set -euo pipefail

fixtures="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"

# Override the Bazel executable or choose a separate fixture output directory if needed.
bazel_command="${BAZEL:-bazel}"
output="${1:-$fixtures}"
mkdir -p "$output"
output="$(cd "$output" && pwd)"
cd "$fixtures/../../demo"

generate() {
  local name="$1" query="$2" inputs_flag="$3" temp
  temp="$(mktemp "$output/.$name.XXXXXX")"
  if "$bazel_command" query "$query" --output=proto --order_output=full \
    "$inputs_flag" --noproto:locations --proto:output_rule_attrs=name,srcs,deps,visibility > "$temp"; then
    mv "$temp" "$output/$name.pb"
  else
    rm -f "$temp"
    return 1
  fi
}

generate full 'deps(//app:main)' --proto:rule_inputs_and_outputs
generate filtered 'kind("cc_.* rule", deps(//app:main))' --proto:rule_inputs_and_outputs
generate no-rule-inputs 'deps(//app:main)' --noproto:rule_inputs_and_outputs
