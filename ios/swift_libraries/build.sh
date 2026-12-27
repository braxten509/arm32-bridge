#!/usr/bin/env bash
# Builds Swift's open libraries for the iPhone, on a Mac with Xcode, into $OUT.
# See README.md. `build.rs` packs them into Game Bridge.
#
#   build.sh           everything
#   build.sh layers    only the layers over Apple's frameworks (the core must be built)
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
if [ "$(uname)" != Darwin ]; then
    echo "build.sh: needs a Mac with Xcode (README.md says how to copy the result)" >&2
    exit 1
fi
CACHE=$("$HERE/fetch.sh")
OUT=${SWIFT_LIBRARIES:-$HOME/.cache/gamebridge/swift-libraries}
SDK=$(xcrun -sdk iphoneos --show-sdk-path)
RUNTIMES=$CACHE/core/Runtimes
BUILD=$CACHE/build/core
EXTRAS=(StringProcessing Synchronization Observation Distributed)

build_core() {
    local cmake=$CACHE/cmake/CMake.app/Contents/bin/cmake
    # Copies the shared sources to where the standalone build expects them.
    (cd "$RUNTIMES" && "$cmake" -DStringProcessing_ROOT_DIR="$CACHE" -P Resync.cmake >/dev/null)
    # The least iPhone version must be known before Apple's own recipe is read. No file of
    # Xcode's may be linked in, and nothing that only Apple's own tools read is wanted.
    "$cmake" -G Ninja -S "$RUNTIMES/Core" -B "$BUILD" \
        -DCMAKE_MAKE_PROGRAM="$CACHE/ninja" \
        -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 \
        -C "$RUNTIMES/Core/cmake/caches/Vendors/Apple/arm64-iPhoneOS.cmake" \
        -DCMAKE_TOOLCHAIN_FILE="$RUNTIMES/Core/cmake/caches/Vendors/Apple/Darwin.toolchain.cmake" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_SYSROOT=iphoneos -DCMAKE_OSX_ARCHITECTURES=arm64 \
        -DCMAKE_Swift_FLAGS="-Xfrontend -disable-availability-checking" \
        -DCMAKE_DISABLE_FIND_PACKAGE_SwiftSwiftDirectRuntime=ON \
        -DSwiftCore_ENABLE_CRASH_REPORTER_CLIENT=OFF -DSwiftCore_ENABLE_BACKTRACING=OFF \
        -DSwiftCore_ENABLE_STDLIB_TRACING=OFF \
        -DSwiftCore_ENABLE_CONCURRENCY=ON -Ddispatch_IMPLIB="$SDK/usr/lib/libSystem.tbd"
    "$CACHE/ninja" -C "$BUILD"
}

# Builds one supplemental library (StringProcessing, Synchronization, Observation, or Distributed).
# Xcode's helper libraries for older iPhones are not linked in: Distributed would ask for them.
build_extra() {
    local cmake=$CACHE/cmake/CMake.app/Contents/bin/cmake name=$1
    "$cmake" -G Ninja -S "$RUNTIMES/Supplemental/$name" -B "$CACHE/build/$name" \
        -DCMAKE_MAKE_PROGRAM="$CACHE/ninja" \
        -DCMAKE_OSX_DEPLOYMENT_TARGET=13.0 \
        -C "$RUNTIMES/Supplemental/$name/cmake/caches/Vendors/Apple/arm64-iPhoneOS.cmake" \
        -DCMAKE_BUILD_TYPE=Release -DCMAKE_OSX_SYSROOT=iphoneos -DCMAKE_OSX_ARCHITECTURES=arm64 \
        -DBUILD_SHARED_LIBS=ON -DSwiftCore_DIR="$BUILD/cmake/SwiftCore" \
        -DCMAKE_CXX_FLAGS="-I$BUILD/include" \
        -DCMAKE_Swift_FLAGS="-Xfrontend -disable-availability-checking -runtime-compatibility-version none" \
        -DCMAKE_DISABLE_FIND_PACKAGE_SwiftSwiftDirectRuntime=ON
    "$CACHE/ninja" -C "$CACHE/build/$name"
}

# Whether a supplemental library already has a built dylib in the cache.
extra_built() {
    local name=$1 matches
    matches=$(find "$CACHE/build/$name" -maxdepth 2 -name '*.dylib' 2>/dev/null || true)
    [ -n "$matches" ]
}

# Text searching, locks without waiting, watched objects and distant actors: small libraries on the core.
build_extras() {
    local name
    for name in "${EXTRAS[@]}"; do
        build_extra "$name"
    done
}

# Ensures every supplemental library needed for packaging exists during a layers-only rebuild.
build_missing_extras() {
    local name
    for name in "${EXTRAS[@]}"; do
        extra_built "$name" || build_extra "$name"
    done
}

# Copies every library to $OUT, each named as on an iPhone and without debug names.
pack() {
    local file name needed changes
    mkdir -p "$OUT"
    for file in "$BUILD"/{Core,SwiftOnoneSupport,Concurrency}/*.dylib "$CACHE"/build/layers/libraries/*.dylib \
        "$CACHE"/build/StringProcessing/*/*.dylib "$CACHE"/build/{Synchronization,Observation,Distributed}/*.dylib; do
        name=$(basename "$file")
        cp "$file" "$OUT/$name.partial"
        changes=()
        while read -r needed; do
            changes+=(-change "@rpath/$needed" "/usr/lib/swift/$needed")
        done < <(otool -L "$file" | sed -n 's|^.@rpath/\([^ ]*\) .*|\1|p')
        xcrun install_name_tool -id "/usr/lib/swift/$name" ${changes[@]+"${changes[@]}"} "$OUT/$name.partial" 2>/dev/null
        xcrun strip -x "$OUT/$name.partial" 2>/dev/null
        mv "$OUT/$name.partial" "$OUT/$name"
    done
}

if [ "${1:-all}" != layers ]; then
    build_core
    build_extras
else
    build_missing_extras
fi
"$HERE/build_layers.sh" "$CACHE"
pack
echo "$OUT"
