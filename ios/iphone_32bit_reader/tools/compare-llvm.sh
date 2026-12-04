#!/usr/bin/env bash
# Diffs decoded Mach-O32 tables against LLVM tools for a real 32-bit program.
#
# Compares every rebase, bind, weak-bind, lazy-bind, symbol table, section, and
# export trie line from examples/inspect.rs against llvm-objdump and llvm-nm,
# failing on any difference. Supports an optional EXPECT_PLAN summary assertion.
#
# Run directly or by tools/run-checks.sh. Depends on cargo, llvm-objdump,
# llvm-nm, diff, and ios/iphone_32bit_reader/examples/inspect.rs.
#
# Main parts, in order: argument and path setup, building inspect, the compare
# helper, table diffs (fixups, symbols, sections, exports), and plan check.
#
# usage: compare-llvm.sh <program> <label> [arch]   (arch e.g. armv7 for universal files)
set -euo pipefail
program=$1
label=$2
architecture=${3:-}
crate_root=$(cd "$(dirname "$0")/.." && pwd)
output_folder=${OUT_DIR:-$HOME/.cache/ios-debug/missing/scratch-iphone_32bit_reader/compare}/$label
mkdir -p "$output_folder"
architecture_flag=()
[[ -n $architecture ]] && architecture_flag=(--arch="$architecture")

cargo build --quiet --release --example inspect --manifest-path "$crate_root/Cargo.toml"
inspect_binary=$(cargo metadata --format-version 1 --no-deps --manifest-path "$crate_root/Cargo.toml" \
  | sed -n 's/.*"target_directory":"\([^"]*\)".*/\1/p')/release/examples/inspect

"$inspect_binary" "$program" > "$output_folder/summary.txt"
cat "$output_folder/summary.txt"

status=0
compare() { # name ours theirs
  if diff -u "$3" "$2" > "$output_folder/$1.diff"; then
    echo "MATCH $1: $(wc -l < "$2") lines"
  else
    echo "DIFF $1: see $output_folder/$1.diff ($(grep -c '^[-+][^-+]' "$output_folder/$1.diff") changed lines)"
    status=1
  fi
}

"$inspect_binary" "$program" --fixups > "$output_folder/fixups.ours"
llvm-objdump --macho "${architecture_flag[@]}" --rebase --bind --lazy-bind --weak-bind "$program" \
  | sed -n '/^Rebase table:/,$p' | grep -v '^$' > "$output_folder/fixups.llvm"
compare fixups "$output_folder/fixups.ours" "$output_folder/fixups.llvm"

"$inspect_binary" "$program" --symbols > "$output_folder/symbols.ours"
llvm-nm "${architecture_flag[@]}" -a -p -x "$program" | grep -E '^[0-9a-f]{8} ' > "$output_folder/symbols.llvm"
compare symbols "$output_folder/symbols.ours" "$output_folder/symbols.llvm"

"$inspect_binary" "$program" --sections > "$output_folder/sections.ours"
llvm-objdump --macho "${architecture_flag[@]}" -h "$program" \
  | awk '$1 ~ /^[0-9]+$/ {print $1, $2, $3, $4}' > "$output_folder/sections.llvm"
compare sections "$output_folder/sections.ours" "$output_folder/sections.llvm"

# Both sorted: llvm prints in trie walk order, ours by name.
"$inspect_binary" "$program" --exports | LC_ALL=C sort > "$output_folder/exports.ours"
llvm-objdump --macho "${architecture_flag[@]}" --exports-trie "$program" \
  | { grep -E '^0x' || true; } | LC_ALL=C sort > "$output_folder/exports.llvm"
compare exports "$output_folder/exports.ours" "$output_folder/exports.llvm"

if [[ -n ${EXPECT_PLAN:-} ]]; then
  if grep -q "^plan: ${EXPECT_PLAN} " "$output_folder/summary.txt"; then
    echo "MATCH plan: $EXPECT_PLAN"
  else
    echo "DIFF plan: wanted '$EXPECT_PLAN', got '$(grep '^plan' "$output_folder/summary.txt")'"
    status=1
  fi
fi
exit $status
