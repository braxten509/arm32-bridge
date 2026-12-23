#!/bin/bash
# Runs the iPhone layer's unit tests on the PC under qemu-aarch64.
#
# Run by developers to execute ARM64-only Rust unit tests without a phone. Uses cargo,
# pc-environment.sh for the compiler settings, and qemu-aarch64.
#
# Usage: test-pc.sh [test name filter]
#
# Main parts, in order: reading the PC build settings, running normal
# gamebridge-ios library tests, and running ignored Unicorn GIL-mode tests with ARM32_PARALLEL=0.
set -e
# shellcheck source=/dev/null
source "$(dirname "$0")/pc-environment.sh"
cd "$PC_ROOT"
cargo test --release --target "$PC_TARGET" --target-dir "$PC_OUTPUT" -p gamebridge-ios --lib -- "$@"
# The ignored tests are GIL mode's (Unicorn, the checker): one thread runs game code at a time.
ARM32_PARALLEL=0 cargo test --release --target "$PC_TARGET" --target-dir "$PC_OUTPUT" -p gamebridge-ios --lib -- --ignored "$@"
