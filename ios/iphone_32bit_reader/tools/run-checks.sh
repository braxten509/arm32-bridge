#!/usr/bin/env bash
# Runs unit tests, Android build check, and LLVM diffs for iphone_32bit_reader.
#
# Executes cargo test, an aarch64-linux-android cargo check, and compare-llvm.sh
# for each real program given as "<label>=<path>[@arch]". Any matching
# EXPECT_<LABEL> variable (upper-cased) is passed through as EXPECT_PLAN.
#
# Run manually from the terminal or CI. Depends on cargo, the Android Rust
# target, and ios/iphone_32bit_reader/tools/compare-llvm.sh.
#
# Main parts, in order: path and status setup, the step helper, Cargo test and
# check invocations, the per-program LLVM diff loop, and the final summary.
#
# usage: run-checks.sh [label=path[@arch] ...]
set -uo pipefail
crate_root=$(cd "$(dirname "$0")/.." && pwd)
status=0
step() { echo "== $*"; "$@" || { echo "FAILED: $*"; status=1; }; }

step cargo test --manifest-path "$crate_root/Cargo.toml"
step cargo check --all-targets --target aarch64-linux-android --manifest-path "$crate_root/Cargo.toml"
for input in "$@"; do
  label=${input%%=*}
  remainder=${input#*=}
  program_path=${remainder%@*}
  architecture_args=()
  if [[ $remainder == *@* ]]; then
    architecture_args=("${remainder##*@}")
  fi
  expect_variable="EXPECT_${label^^}"
  expect_variable=${expect_variable//-/_}
  EXPECT_PLAN=${!expect_variable:-} step "$crate_root/tools/compare-llvm.sh" "$program_path" "$label" "${architecture_args[@]}"
done
echo "== overall: $([[ $status == 0 ]] && echo PASS || echo FAIL)"
exit $status
