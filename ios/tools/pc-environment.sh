#!/bin/bash
# Settings for building and running ARM64 Linux programs on the PC. Sourced, not run.
#
# Sourced by build-pc.sh, run-pc.sh and test-pc.sh. Uses pc-cc.sh and pc-cxx.sh, the Android NDK's
# llvm-ar, and the ARM64 Linux system folder (an unpacked arm64 buildpack-deps:bookworm image).
#
# Environment variables: PC_SYSROOT (that system folder, default ~/.cache/aarch64-sysroot) and
# TARGET_DIR (build output, default the project's target/).
#
# Main parts, in order: folders, a check that the system folder is there, and the compiler, linker
# and qemu settings cargo reads.
PC_TOOLS=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
PC_ROOT=$(cd "$PC_TOOLS/../.." && pwd)
PC_TARGET=aarch64-unknown-linux-gnu
export PC_SYSROOT=${PC_SYSROOT:-$HOME/.cache/aarch64-sysroot}
# Read by the scripts that source this file.
# shellcheck disable=SC2034
PC_OUTPUT=${TARGET_DIR:-$PC_ROOT/target}
# Read by the scripts that source this file.
# shellcheck disable=SC2034
PC_RELEASE=$PC_OUTPUT/$PC_TARGET/release

if [ ! -e "$PC_SYSROOT/usr/include/stdio.h" ]; then
  echo "missing the ARM64 Linux system folder $PC_SYSROOT: unpack the arm64 image of" \
    "buildpack-deps:bookworm there and make its absolute links relative" >&2
  exit 1
fi

export CC_aarch64_unknown_linux_gnu=$PC_TOOLS/pc-cc.sh
export CXX_aarch64_unknown_linux_gnu=$PC_TOOLS/pc-cxx.sh
export AR_aarch64_unknown_linux_gnu=$HOME/Android/Sdk/ndk/30.0.16248370/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-ar
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=$PC_TOOLS/pc-cc.sh
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_RUNNER="qemu-aarch64 -L $PC_SYSROOT"
# Unicorn (the translator's engine, used for 32-bit games) is built for the target too.
export CMAKE_SYSTEM_NAME=Linux CMAKE_SYSTEM_PROCESSOR=aarch64
export BINDGEN_EXTRA_CLANG_ARGS_aarch64_unknown_linux_gnu="--target=aarch64-linux-gnu --sysroot=$PC_SYSROOT"
