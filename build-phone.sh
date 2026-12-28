#!/bin/bash
# Builds the phone (arm64 Android) binary. Android has no libpthread, but
# Unicorn's CMake links it, so an empty stand-in archive is put on the path.
# TARGET=x86_64-linux-android builds the copy for the PC's Android emulator.
# CARGO_COMMAND=rustc takes the options only `cargo rustc` knows (tools/build-app.sh).
set -e
cd "$(dirname "$0")"
export LDFLAGS="-L$PWD/android-link-stubs"
cargo "${CARGO_COMMAND:-build}" --release --target "${TARGET:-aarch64-linux-android}" "$@"
