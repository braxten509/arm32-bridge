#!/usr/bin/env bash
# Fetches the pinned open Swift sources and the build tools into $CACHE, on a Mac.
#
# Applies our small changes too. Safe to run again. Needs git, curl and the network the first time.
#
#   core     Swift 6.4.4: the standard library and its async part (Apache 2.0 with runtime exception)
#   swift-experimental-string-processing   Swift 6.4.4: text searching (the folder name is Swift's own)
#   layers   Swift 5.2.5: the last release whose sources hold Swift's layers over Apple's frameworks
#   combine  OpenCombine: an open rebuild of Apple's Combine (MIT)
#   foundation   swift-foundation 6.4.4, collections 1.1.6 and icu (ICU 76): the open Foundation and what it
#            stands on (Apache 2.0 with runtime exception; ICU's own license)
#   markdown swift-cmark, the reader of Markdown (BSD and MIT)
#   system   apple/swift-system 1.9.1: the source of Apple's System (Apache 2.0 with runtime exception)
set -euo pipefail
# Clear any Git hook variables (such as GIT_DIR from pre-commit) so git -C talks to our copies alone.
unset GIT_DIR GIT_WORK_TREE GIT_INDEX_FILE GIT_PREFIX GIT_COMMON_DIR GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES

HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=${SWIFT_LIBRARIES_CACHE:-$HOME/.cache/gamebridge/swift-build}
SWIFT=https://github.com/swiftlang/swift
# The checksums their makers publish.
CMAKE_SUM=3be85f5b999e327b1ac7d804cbc9acd767059e9f603c42ec2765f6ab68fbd367
NINJA_SUM=da7797794153629aca5570ef7c813342d0be214ba84632af886856e8f0063dd9
CMAKE=https://github.com/Kitware/CMake/releases/download/v4.1.2/cmake-4.1.2-macos-universal.tar.gz
NINJA=https://github.com/ninja-build/ninja/releases/download/v1.13.1/ninja-mac.zip
mkdir -p "$CACHE"

# fetch NAME LINK COMMIT FOLDER...: a checkout of only these folders, with NAME.patch applied if there is one.
fetch() {
    local source=$CACHE/$1 link=$2 commit=$3 patch=$HERE/$1.patch
    shift 3
    if [ ! -d "$source/.git" ]; then
        rm -rf "$source.partial"
        git init -q "$source.partial"
        git -C "$source.partial" remote add origin "$link"
        git -C "$source.partial" fetch -q --depth 1 --filter=blob:none origin "$commit"
        mv "$source.partial" "$source"
    fi
    if [ "$(git -C "$source" rev-parse -q --verify HEAD || true)" != "$commit" ]; then
        git -C "$source" sparse-checkout set --no-cone "${@/#//}"
        git -C "$source" -c advice.detachedHead=false checkout -q "$commit"
    fi
    # Already applied, or applied now. A patch that changed since needs fresh sources.
    if [ -f "$patch" ] && ! git -C "$source" apply --check --reverse "$patch" 2>/dev/null; then
        git -C "$source" apply "$patch" || { echo "fetch.sh: move $source away and run this again" >&2; exit 1; }
    fi
}

fetch core "$SWIFT" 92e53ed5986fdf5c873876b5fb2ea6e0e4143eda \
    stdlib Runtimes include cmake utils lib/Demangling lib/Threading
fetch layers "$SWIFT" 71d85a7c28eed8f46241649a723ddf23989139c6 \
    stdlib/public/Darwin stdlib/public/Platform stdlib/public/SwiftShims stdlib/public/runtime utils
fetch combine https://github.com/OpenCombine/OpenCombine 1c6f02c7ed8140c0ba7a783aaddb6e0685a0037b Sources
fetch foundation https://github.com/swiftlang/swift-foundation 3b2296d9ed86ccc4e653fe8190de568d75c94b47 Sources
fetch collections https://github.com/apple/swift-collections c11818f3cae0780656baa430b49e7f163f08dffd Sources
fetch icu https://github.com/swiftlang/swift-foundation-icu f986d0728da0766cf81f371521b909d4a11681d2 icuSources
fetch markdown https://github.com/swiftlang/swift-cmark 08ddb528923cc1a6527e02b7a1aee9e516ca749a src extensions
fetch system https://github.com/apple/swift-system 97add3185a407c9c2a8b5a09578c49bda2706dba Sources

SEARCHING=$CACHE/swift-experimental-string-processing
SEARCHING_COMMIT=1aff0639198e4dd7845c16d24f9700f77b975609
if [ -d "$SEARCHING" ] && [ "$(git -C "$SEARCHING" rev-parse -q --verify HEAD || true)" != "$SEARCHING_COMMIT" ]; then
    echo "fetch.sh: move $SEARCHING away and run this again" >&2
    exit 1
fi
if [ ! -d "$SEARCHING" ]; then
    rm -rf "$SEARCHING.partial"
    git init -q "$SEARCHING.partial"
    git -C "$SEARCHING.partial" fetch -q --depth 1 https://github.com/swiftlang/swift-experimental-string-processing \
        "$SEARCHING_COMMIT"
    git -C "$SEARCHING.partial" -c advice.detachedHead=false checkout -q FETCH_HEAD
    mv "$SEARCHING.partial" "$SEARCHING"
fi

# download LINK CHECKSUM FILE: nothing is unpacked or run before its checksum is right.
download() {
    curl -fsSLo "$3" "$1"
    echo "$2  $3" | shasum -a 256 -c - >&2
}

if [ ! -d "$CACHE/cmake" ]; then
    rm -rf "$CACHE/cmake.partial"
    mkdir -p "$CACHE/cmake.partial"
    download "$CMAKE" "$CMAKE_SUM" "$CACHE/cmake.tar.gz"
    tar xzf "$CACHE/cmake.tar.gz" -C "$CACHE/cmake.partial" --strip-components 1
    mv "$CACHE/cmake.partial" "$CACHE/cmake"
    rm "$CACHE/cmake.tar.gz"
fi
if [ ! -x "$CACHE/ninja" ]; then
    rm -rf "$CACHE/ninja.partial"
    download "$NINJA" "$NINJA_SUM" "$CACHE/ninja.zip"
    unzip -qo "$CACHE/ninja.zip" -d "$CACHE/ninja.partial"
    mv "$CACHE/ninja.partial/ninja" "$CACHE/ninja"
    rm -r "$CACHE/ninja.zip" "$CACHE/ninja.partial"
fi
echo "$CACHE"
