#!/bin/bash
# The C compiler (and linker) for building ARM64 Linux programs on the PC.
#
# Used by pc-environment.sh, which hands it to cargo and the build scripts. Uses the system's clang
# and lld, and the ARM64 Linux system folder PC_SYSROOT (default ~/.cache/aarch64-sysroot).
SYSROOT=${PC_SYSROOT:-$HOME/.cache/aarch64-sysroot}
exec clang --target=aarch64-linux-gnu --sysroot="$SYSROOT" -fuse-ld=lld "$@"
