#!/bin/bash
# Builds the project for ARM64 Linux, so it can run on the PC under qemu-aarch64.
#
# Run by developers and by run-pc.sh. Uses pc-environment.sh for the compiler settings and cargo.
#
# Usage: build-pc.sh [cargo build options...], for example build-pc.sh -p gamebridge-ios
#
# Programs land in target/aarch64-unknown-linux-gnu/release (TARGET_DIR changes target/).
set -e
# shellcheck source=/dev/null
source "$(dirname "$0")/pc-environment.sh"
cd "$PC_ROOT"
cargo build --release --target "$PC_TARGET" --target-dir "$PC_OUTPUT" "$@"
