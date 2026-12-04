#!/bin/bash
# Builds the iPhone layer for ARM64 Linux and runs a game under qemu on the PC.
#
# Run by developers to test 64-bit iPhone apps locally with software Mesa rendering. Uses
# ~/.cache/aarch64-cross/build.sh, qemu-aarch64, and the built ios-run binary.
#
# Usage: run-pc.sh <App.app> [ios-run options...]
#
# Environment variables:
#  - IOS_HOME (game's writable folder), IOS_RUN_SECONDS, IOS_LIST_MISSING, IOS_TAPS (see
#    docs/ios-plan.md), IOS_STOP_AFTER;
#  - LOG (log file, default ~/.cache/ios-run.log), TAIL (lines shown, default 20), TIMEOUT (seconds,
#    default 300), LIBGL_ALWAYS_SOFTWARE (default 1).
#
# Main parts, in order: building gamebridge-ios for ARM64 Linux, running ios-run under qemu-aarch64
# with a timeout, printing filtered tail output, and returning the run's exit code (124 on timeout).
APP=$(realpath "$1"); shift
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
LOG=${LOG:-$HOME/.cache/ios-run.log}
# PC tests draw with Mesa in software (no graphics card, no window).
export LIBGL_ALWAYS_SOFTWARE=${LIBGL_ALWAYS_SOFTWARE:-1}
BUILD_LOG=$(mktemp)
trap 'rm -f "$BUILD_LOG"' EXIT
(cd "$ROOT" && SRC="$ROOT" ~/.cache/aarch64-cross/build.sh -p gamebridge-ios) > "$BUILD_LOG" 2>&1
BUILD_STATUS=$?
grep -E '^(error|warning)' -A6 "$BUILD_LOG" | head -60
if [ "$BUILD_STATUS" -ne 0 ]; then
  echo "build failed (exit $BUILD_STATUS); not running"
  exit "$BUILD_STATUS"
fi
timeout "${TIMEOUT:-300}" qemu-aarch64 -L ~/.cache/aarch64-sysroot \
  ~/.cache/aarch64-cross/target/aarch64-unknown-linux-gnu/release/ios-run run "$APP" "$@" > "$LOG" 2>&1
RUN_STATUS=$?
grep -v -E 'fields moved up|signal [0-9]+: ignored' "$LOG" | tail -"${TAIL:-20}"
echo "exit $RUN_STATUS"
exit "$RUN_STATUS"
