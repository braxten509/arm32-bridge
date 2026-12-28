#!/bin/bash
# Runs the iPhone layer's own tests on the PC under qemu-aarch64.
#
# Run by developers to execute ARM64-only tests without a phone. Uses build-pc.sh, pc-environment.sh for
# the compiler settings, and qemu-aarch64. The tests are inside the program itself, so one build serves
# the games and all tests; tests-pc.log beside the program keeps what the tests wrote.
#
# Usage: test-pc.sh [part of a test's name]
#        TESTS_PROGRAM=<ios-run> test-pc.sh ...   uses a finished program instead of building one
#
# Main parts, in order: reading the PC build settings, building, running all tests, and running
# the ignored Unicorn GIL-mode tests with ARM32_PARALLEL=0.
set -e
# shellcheck source=/dev/null
source "$(dirname "$0")/pc-environment.sh"
if [ -z "$TESTS_PROGRAM" ]; then
  "$PC_TOOLS/build-pc.sh" -p gamebridge-ios --features own_tests
  TESTS_PROGRAM=$PC_RELEASE/ios-run
fi
# The tests find their files from the crate's own folder, as Cargo would start them.
cd "$PC_ROOT/ios"
run() { IOS_TESTS_OUTPUT="${TESTS_PROGRAM%/*}/tests-pc.log" qemu-aarch64 -L "$PC_SYSROOT" "$TESTS_PROGRAM" own-tests "$@"; }
run "$@"
# The ignored tests are GIL mode's (Unicorn, the checker): one thread runs game code at a time.
ARM32_PARALLEL=0 run --ignored "$@"
