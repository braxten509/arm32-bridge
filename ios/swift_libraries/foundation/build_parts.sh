#!/usr/bin/env bash
# Builds what Foundation stands on: Swift's collections, the language library ICU, the Markdown reader, C helpers.
#
# Called by ../build_layers.sh before the Foundation layer; done parts are not built again.
#
#   build_parts.sh CACHE     into CACHE/build/foundation, and ICU into CACHE/build/layers/libraries
set -euo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=$1
OUT=$CACHE/build/foundation
LIBRARIES=$CACHE/build/layers/libraries
SDK=$(xcrun -sdk iphoneos --show-sdk-path)
TARGET=arm64-apple-ios13.0
ICU=$CACHE/icu/icuSources
MARKDOWN=$CACHE/markdown
COMPILER=$(xcrun -f clang++)
export HERE OUT SDK TARGET ICU COMPILER
mkdir -p "$OUT"/{modules,objects,icu,markdown} "$LIBRARIES"

# Each is a module of its own, as the open Foundation imports them.
build_collections() {
    local pair name files file
    for pair in InternalCollectionsUtilities:InternalCollectionsUtilities _RopeModule:RopeModule \
        OrderedCollections:OrderedCollections DequeModule:DequeModule; do
        name=${pair%%:*}
        [ -e "$OUT/objects/$name.o" ] && continue
        files=()
        while IFS= read -r file; do files+=("$file"); done < <(
            find "$CACHE/collections/Sources/${pair##*:}" -name '*.swift' | sort
        )
        xcrun swiftc -target "$TARGET" -sdk "$SDK" -O -wmo -swift-version 5 -parse-as-library -suppress-warnings \
            -module-name "$name" -package-name swift-collections -I "$OUT/modules" \
            -Xfrontend -disable-availability-checking -Xfrontend -disable-all-autolinking \
            -emit-module -emit-module-path "$OUT/modules/$name.swiftmodule" \
            -c -o "$OUT/objects/$name.o.partial" "${files[@]}"
        mv "$OUT/objects/$name.o.partial" "$OUT/objects/$name.o"
    done
}

# One C++ file of ICU, for `xargs`.
build_icu_file() {
    local file=$1 object
    object=$OUT/icu/$(tr / _ <<<"${file#"$ICU"/}").o
    [ -e "$object" ] && return
    "$COMPILER" -std=c++20 -target "$TARGET" -isysroot "$SDK" -Os -w -fno-exceptions -fvisibility=default \
        -fvisibility-inlines-hidden -ffunction-sections -fdata-sections -DU_ATTRIBUTE_DEPRECATED= \
        -DU_SHOW_CPLUSPLUS_API=1 -DU_SHOW_INTERNAL_API=1 -DU_STATIC_IMPLEMENTATION -DU_TIMEZONE=timezone \
        '-DU_TIMEZONE_PACKAGE="icutz44l"' -DSTD_INSPIRED -DMAC_OS_X_VERSION_MIN_REQUIRED=101500 -DU_HAVE_STRTOD_L=1 \
        -DU_HAVE_XLOCALE_H=1 -DU_HAVE_STRING_VIEW=1 -DU_DISABLE_RENAMING=1 -DU_COMBINED_IMPLEMENTATION \
        -DU_COMMON_IMPLEMENTATION -DU_I18N_IMPLEMENTATION -DU_IO_IMPLEMENTATION '-DICU_DATA_DIR="/usr/share/icu/"' \
        -DUSE_PACKAGE_DATA=1 -DAPPLE_ICU_CHANGES=1 -DUCHAR_TYPE=char16_t -DU_PLATFORM_IS_DARWIN_BASED=0 \
        -I"$ICU/include" -I"$ICU/common" -I"$ICU/io" -I"$ICU/i18n" -c "$file" -o "$object.partial"
    mv "$object.partial" "$object"
}
export -f build_icu_file

# A library of its own that shows only the C calls, with its data shortened to what Foundation reads.
build_icu() {
    local version=76 library=$LIBRARIES/libswift_FoundationICU.dylib
    [ -e "$library" ] && return
    [ -e "$OUT/icu/data.bin" ] || python3 "$HERE/icu_data.py" "$ICU/common" "$OUT/icu/data.bin" >&2
    # $1 is expanded by each worker bash, not here.
    # shellcheck disable=SC2016
    find "$ICU/common" "$ICU/i18n" "$ICU/io" -name '*.cpp' ! -name icu_packaged_data.cpp -print0 |
        xargs -0 -P 8 -n 1 bash -c 'build_icu_file "$1"' _
    printf '.section __TEXT,__const\n.globl _icudt%s_dat\n.p2align 14\n_icudt%s_dat:\n.incbin "%s"\n' \
        "$version" "$version" "$OUT/icu/data.bin" >"$OUT/icu/data.s"
    xcrun clang -target "$TARGET" -isysroot "$SDK" -c "$OUT/icu/data.s" -o "$OUT/icu/data.o"
    nm -gjU "$OUT"/icu/*.cpp.o 2>/dev/null | grep -E '^_(u|U)[a-zA-Z0-9]*_[a-zA-Z]' | sort -u >"$OUT/icu/calls.txt"
    xcrun clang++ -target "$TARGET" -isysroot "$SDK" -dynamiclib -w -Wl,-dead_strip \
        -Wl,-exported_symbols_list,"$OUT/icu/calls.txt" -Wl,-not_for_dyld_shared_cache \
        -Wl,-install_name,/usr/lib/swift/libswift_FoundationICU.dylib -o "$library.partial" "$OUT"/icu/*.o
    strip -x "$library.partial"
    mv "$library.partial" "$library"
}

build_native_files() {
    local name file object shims=$CACHE/foundation/Sources/_FoundationCShims
    for name in string_shims platform_shims; do
        xcrun clang -target "$TARGET" -isysroot "$SDK" -O2 -w -I "$shims/include" -c "$shims/$name.c" \
            -o "$OUT/objects/$name.o"
    done
    for file in "$MARKDOWN"/src/*.c "$MARKDOWN"/extensions/*.c; do
        object=$OUT/markdown/$(basename "$file").o
        [ "$(basename "$file")" = main.c ] || [ -e "$object" ] && continue
        xcrun clang -target "$TARGET" -isysroot "$SDK" -Os -w -DNDEBUG -DCMARK_GFM_STATIC_DEFINE \
            -DCMARK_GFM_EXTENSIONS_STATIC_DEFINE -DCMARK_THREADING -fvisibility=hidden \
            -I "$MARKDOWN/src/include" -I "$MARKDOWN/extensions/include" -I "$MARKDOWN/src" -I "$MARKDOWN/extensions" \
            -c "$file" -o "$object"
    done
}

build_collections
build_native_files
build_icu
