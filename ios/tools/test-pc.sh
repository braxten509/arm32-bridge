#!/bin/bash
# Runs the iPhone layer's unit tests on the PC under qemu-aarch64.
#
# Run by developers to execute ARM64-only Rust unit tests without a phone. Uses cargo, the cross
# toolchain in ~/.cache/aarch64-cross, the Android NDK's llvm-ar, and qemu-aarch64.
#
# Usage: test-pc.sh [test name filter]
#
# Main parts, in order: exporting ARM64 cross-compilation and qemu runner variables, running normal
# gamebridge-ios library tests, and running ignored Unicorn GIL-mode tests with ARM32_PARALLEL=0.
set -e
CROSS_ROOT=~/.cache/aarch64-cross
export CC_aarch64_unknown_linux_gnu=$CROSS_ROOT/cc CXX_aarch64_unknown_linux_gnu=$CROSS_ROOT/cxx
export AR_aarch64_unknown_linux_gnu=$HOME/Android/Sdk/ndk/30.0.16248370/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=$CROSS_ROOT/cc
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64 -L $HOME/.cache/aarch64-sysroot"
# Unicorn (the translator's engine, used for 32-bit games) is built for the target too.
export CMAKE_SYSTEM_NAME=Linux CMAKE_SYSTEM_PROCESSOR=aarch64
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu --sysroot=$HOME/.cache/aarch64-sysroot"
cd "$(dirname "$0")/../.."
cargo test --release --target aarch64-unknown-linux-gnu --target-dir "${TARGET_DIR:-$CROSS_ROOT/target}" -p gamebridge-ios --lib -- "$@"
# The ignored tests are GIL mode's (Unicorn, the checker): one thread runs game code at a time.
ARM32_PARALLEL=0 cargo test --release --target aarch64-unknown-linux-gnu --target-dir "${TARGET_DIR:-$CROSS_ROOT/target}" -p gamebridge-ios --lib -- --ignored "$@"
