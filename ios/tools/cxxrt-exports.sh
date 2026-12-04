#!/bin/bash
# Rewrites ios/cxxrt/exports.txt with C++ runtime symbols games may import.
#
# Run manually after updating ios/cxxrt objects compiled by ios/build.rs. Uses the Android NDK's
# llvm-nm and llvm-cxxfilt to emit one "F name" (function) or "D name" (data) entry per line.
#
# Usage: cxxrt-exports.sh OUT_DIR/cxxrt/{src,libsupcxx}-*.o
#
# Left out on purpose:
#  - names taking the host's FILE (a game's FILE is not the host's);
#  - long double entry points and numeric_limits<long double>: Apple's long double is 64-bit, the
#    host's 128-bit (their type_info stays);
#  - variadic functions and ones taking a va_list (only std::__convert_from_v, which no game we know
#    imports): Apple's arm64 passes variadic arguments on the stack in 8-byte slots, the host in
#    registers, and its va_list is a different type;
#  - Game Bridge's own glue (gamebridge_*, gb_*, __gamebridge::) and compiler helpers (DW.ref.*).
#
# Main parts, in order: extracting defined external symbols with llvm-nm, demangling and filtering
# excluded ABIs, writing ios/cxxrt/exports.txt, and printing the final count.
set -e
TOOLCHAIN_BIN=$HOME/Android/Sdk/ndk/30.0.16248370/toolchains/llvm/prebuilt/linux-x86_64/bin
OUTPUT_PATH="$(dirname "$0")/../cxxrt/exports.txt"
SYMBOL_LIST=$(mktemp -p "$(dirname "$OUTPUT_PATH")" .exports.XXXXXX)
"$TOOLCHAIN_BIN/llvm-nm" -P --defined-only --extern-only "$@" 2>/dev/null \
  | awk 'NF >= 2 && $1 !~ /:$/ { print $2, $1 }' | sort -u -k2,2 > "$SYMBOL_LIST"
{
  echo "# C++ runtime names registered for games (made by ios/tools/cxxrt-exports.sh)."
  while read -r kind name; do
    case "$kind" in T|W|i) export_kind=F ;; *) export_kind=D ;; esac
    plain=$("$TOOLCHAIN_BIN/llvm-cxxfilt" "$name")
    case "$plain" in *_IO_FILE*|*__sFILE*|gamebridge_*|gb_*|*__gamebridge::*|DW.ref.*) continue ;; esac
    # Apple's arm64 passes variadic arguments on the stack, the host in
    # registers; va_list differs too. None is imported by a game we know.
    case "$plain" in *"...)"*|*va_list*) continue ;; esac
    if [[ "$plain" == *"long double"* && "$name" != _ZTI* && "$name" != _ZTS* ]]; then continue; fi
    echo "$export_kind $name"
  done < "$SYMBOL_LIST"
} > "$OUTPUT_PATH"
rm -f "$SYMBOL_LIST"
echo "$(grep -c '^[FD] ' "$OUTPUT_PATH") names in $OUTPUT_PATH"
