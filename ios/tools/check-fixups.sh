#!/bin/bash
# Compares ios-run's Mach-O fix-up lists with llvm-objdump's for one program.
#
# Run manually to verify the Mach-O rebase, bind, lazy-bind, and weak-bind parser in ios-run. Uses
# llvm-lipo, llvm-objdump, awk, sort, cmp, and diff alongside a built ios-run binary.
#
# Usage: check-fixups.sh <program (universal or 64-bit)> [ios-run binary]
#
# Main parts, in order: thinning the input binary, collecting fix-up tables from ios-run and
# llvm-objdump, normalizing rows, and diffing each fix-up kind.
set -euo pipefail
PROGRAM=$1
RUNNER=${2:-$(dirname "$0")/../../target/release/ios-run}
WORK_FOLDER=$(mktemp -d)
trap 'rm -rf "$WORK_FOLDER"' EXIT
llvm-lipo "$PROGRAM" -thin arm64 -output "$WORK_FOLDER/thin" 2>/dev/null || cp "$PROGRAM" "$WORK_FOLDER/thin"
"$RUNNER" fixups "$WORK_FOLDER/thin" > "$WORK_FOLDER/ours"
# Apple's tool: rebase rows end in "pointer"; bind rows hold address, type, addend, dylib, symbol.
llvm-objdump --macho --rebase "$WORK_FOLDER/thin" | awk '$NF=="pointer"{print "rebase " $3}' | sort > "$WORK_FOLDER/apple-rebase"
llvm-objdump --macho --bind "$WORK_FOLDER/thin" | awk '$4=="pointer"{print "bind " $3 " " $5 " " $6 " " $7}' | sort > "$WORK_FOLDER/apple-bind"
llvm-objdump --macho --lazy-bind "$WORK_FOLDER/thin" | awk '$3 ~ /^0x/ && NF>=5{print "lazy " $3 " 0 " $4 " " $5}' | sort > "$WORK_FOLDER/apple-lazy"
llvm-objdump --macho --weak-bind "$WORK_FOLDER/thin" | awk '$4=="pointer"{print "weak " $3 " " $5 " " $6}' | sort > "$WORK_FOLDER/apple-weak"
normalize() { awk '{ $2 = sprintf("0x%x", strtonum($2)); if (NF >= 4 && $1 != "weak") sub(/\..*/, "", $4); print }' | sort; }
status=0
for kind in rebase bind lazy weak; do
  case $kind in
    weak) grep "^weak " "$WORK_FOLDER/ours" | awk '{print $1, $2, $3, $5}' | normalize > "$WORK_FOLDER/ours-$kind" ;;
    *) grep "^$kind " "$WORK_FOLDER/ours" | normalize > "$WORK_FOLDER/ours-$kind" ;;
  esac
  normalize < "$WORK_FOLDER/apple-$kind" > "$WORK_FOLDER/apple-$kind.n"
  ours_count=$(wc -l < "$WORK_FOLDER/ours-$kind"); apple_count=$(wc -l < "$WORK_FOLDER/apple-$kind.n")
  if cmp -s "$WORK_FOLDER/ours-$kind" "$WORK_FOLDER/apple-$kind.n"; then
    echo "$kind: $ours_count match"
  else
    echo "$kind: DIFFERENT (ours $ours_count, Apple's tool $apple_count)"; { diff "$WORK_FOLDER/ours-$kind" "$WORK_FOLDER/apple-$kind.n" || true; } | head -5
    status=1
  fi
done
exit $status
