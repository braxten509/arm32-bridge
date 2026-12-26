#!/usr/bin/env bash
# Builds Swift 5.2's open layers over Apple's frameworks for the iPhone, each into its own library.
#
# Called by build.sh, which built the core first; errors stay in build/layers/errors.
#
#   build_layers.sh CACHE [LAYER...]    all layers, or only these
# No -u: the old bash of a Mac takes an empty list for an unset one.
set -eo pipefail

HERE=$(cd "$(dirname "$0")" && pwd)
CACHE=$1
shift
SOURCE=$CACHE/layers/stdlib/public
COMBINE=$CACHE/combine/Sources
CORE=$CACHE/core
OUT=$CACHE/build/layers
SDK=$(xcrun -sdk iphoneos --show-sdk-path)
TARGET=arm64-apple-ios13.0
# Each comes after the ones it is built on.
ORDER=(Darwin ObjectiveC CoreFoundation Combine Dispatch CoreGraphics Foundation simd os QuartzCore
    CoreAudio CoreMedia Metal CoreImage UniformTypeIdentifiers CoreText Accessibility Symbols
    CoreTransferable UIKit GLKit ModelIO MetalKit SpriteKit SceneKit
    AVFoundation CoreLocation CoreData GameplayKit MapKit MediaPlayer Photos ARKit Network
    SwiftUI _SpriteKit_SwiftUI _SceneKit_SwiftUI _QuickLook_SwiftUI)

# Our own files for a framework: a whole layer of ours, or what we add to one of Swift's.
own_folder() {
    local name
    name=$(sed -E 's/([a-z])([A-Z])/\1_\2/g' <<<"$1" | tr '[:upper:]' '[:lower:]')
    echo "$HERE/frameworks/$name"
}

# The C headers the layers include: Swift's own, less the parts Xcode's compiler already has.
prepare_shims() {
    cp "$SOURCE"/SwiftShims/*.h "$HERE"/shims/*.h "$COMBINE"/COpenCombineHelpers/include/*.h "$OUT/shims/"
    awk '/^module (SwiftShims|SwiftOverlayShims|_SwiftOSOverlayShims|_SwiftXPCOverlayShims) /{skip=1}
        !skip{print} /^}/{skip=0}' "$SOURCE/SwiftShims/module.modulemap" |
        cat - "$HERE/shims/module.modulemap" >"$OUT/shims/module.modulemap"
}

# Today's kit keeps part of Darwin's Swift code in three modules that did not exist then;
# empty ones stand in for them.
prepare_darwin_parts() {
    local number name
    for number in 1 2 3; do
        name=_DarwinFoundation$number
        {
            echo "@_exported import $name"
            sed -n "s/^  explicit module \([A-Za-z0-9_]*\).*/@_exported import $name.\1/p" \
                "$SDK/usr/include/DarwinFoundation$number.modulemap" | grep -v Availability || true
        } >"$OUT/work/$name.swift"
        xcrun swiftc -target "$TARGET" -sdk "$SDK" -parse-as-library -suppress-warnings \
            -module-name "$name" -import-underlying-module -I "$OUT/modules" -enable-library-evolution \
            -emit-module -emit-module-path "$OUT/modules/$name.swiftmodule" "$OUT/work/$name.swift"
    done
}

# Names a layer's Swift files. SwiftUI's lie in folders, next to those of the small libraries built on it.
list_swift() {
    local layer=$1 folder=$2
    if [ "$layer" = SwiftUI ]; then
        find "$folder" -mindepth 2 -name '*.swift' ! -path '*_swiftui/*' ! -path '*/developer_tools_support/*' | sort
    else
        find "$folder" -maxdepth 1 -name '*.swift' ! -name msvcrt.swift | sort
        if [ "$folder" != "$(own_folder "$layer")" ] && [ -d "$(own_folder "$layer")" ]; then
            find "$(own_folder "$layer")" -name '*.swift' | sort
        fi
    fi
}

# Fills SWIFT_FILES with a layer's sources; `.gyb` ones are templates that Swift's tool fills in.
collect_swift() {
    local layer=$1 folder=$2 work=$3 file made
    local templates=("$folder"/*.swift.gyb)
    # Today's compiler looks for CGFloat in CoreFoundation.
    [ "$layer" = CoreFoundation ] && templates+=("$SOURCE/Darwin/CoreGraphics/CGFloat.swift.gyb")
    SWIFT_FILES=()
    for file in "${templates[@]}"; do
        case $layer/$(basename "$file") in Darwin/Glibc* | CoreGraphics/CGFloat*) continue ;; esac
        made=$work/$(basename "$file" .gyb)
        python3 "$CORE/utils/gyb.py" --line-directive "" -DCMAKE_SIZEOF_VOID_P=8 -o "$made" "$file"
        SWIFT_FILES+=("$made")
    done
    if [ "$layer" = Combine ]; then
        for file in "$COMBINE"/OpenCombine/{,*/}*.swift; do
            if [ "$(basename "$file")" = ObservableObject.swift ]; then
                # See `combine/plain_observables.swift`.
                made=$work/ObservableObject.swift
                sed 's/?? ObservableObjectPublisher()/?? lastingPublisher(self)/' "$file" >"$made"
                file=$made
            fi
            SWIFT_FILES+=("$file")
        done
    fi
    while read -r file; do SWIFT_FILES+=("$file"); done < <(list_swift "$layer" "$folder")
}

# Fills OBJECTS with a layer's compiled C and Objective-C files.
compile_others() {
    local layer=$1 folder=$2 work=$3 file sources
    # Not in the line above: the old bash of a Mac reads `local x=(*)` in its own way.
    sources=("$folder"/*.{mm,m,c})
    [ "$layer" = Combine ] && sources=("$COMBINE"/COpenCombineHelpers/*.cpp)
    OBJECTS=()
    for file in "${sources[@]}"; do
        local standard=()
        [[ $file = *.mm || $file = *.cpp ]] && standard=(-std=gnu++20)
        xcrun clang "${standard[@]}" -target "$TARGET" -isysroot "$SDK" -O2 -w -fno-objc-arc \
            -DSWIFT_OBJC_INTEROP=1 -DSWIFT_TARGET_LIBRARY_NAME="swift$layer" -I "$folder" \
            -I "$CORE/include" -I "$CORE/stdlib/include" -I "$CORE/stdlib/public/SwiftShims" \
            -I "$CACHE/build/core/include" -I "$OUT/shims" -c "$file" -o "$work/$(basename "$file").o"
        OBJECTS+=("$work/$(basename "$file").o")
    done
}

# Adds the layers that a layer's own files import to LINKS.
link_imports() {
    local layer=$1 folder=$2 needed
    while read -r needed; do
        [ "$needed" != "$layer" ] && [ -e "$OUT/libraries/libswift$needed.dylib" ] || continue
        case " ${LINKS[*]} " in *"-needed-lswift$needed "*) ;; *) LINKS+=(-Xlinker "-needed-lswift$needed") ;; esac
    done < <(list_swift "$layer" "$folder" | tr '\n' '\0' | xargs -0 sed -n 's/^import \([A-Za-z]*\)$/\1/p' | sort -u)
}

# Fills LINKS with the layers this one needs, by its own list. Every other name is found when
# the library is loaded, as Game Bridge has no list of Apple's libraries to link with.
collect_links() {
    local layer=$1 folder=$2 needed
    LINKS=(-lswiftCore)
    case $layer in Dispatch | Foundation) LINKS+=(-Xlinker -needed-lswiftCombine) ;; esac
    [ "$layer" = Combine ] && return
    if [ "$folder" != "$SOURCE/Darwin/$layer" ] && [ "$layer" != Darwin ]; then
        LINKS+=(-L "$CACHE/build/Observation" -L "$CACHE/build/core/Concurrency" -Xlinker -needed-lswiftObservation
            -Xlinker -needed-lswift_Concurrency)
        # Swift's own answer for a call that phones older than some of our types do not have.
        LINKS+=("$(dirname "$(xcrun -f swiftc)")/../lib/swift/iphoneos/libswiftCompatibilityConcurrency.a")
        link_imports "$layer" "$folder"
        return
    fi
    for needed in $(sed -n 's/^ *SWIFT_MODULE_DEPENDS\(_IOS\)\{0,1\} \([^#]*\).*/\2/p' "$folder/CMakeLists.txt" |
        tr ' ' '\n' | sort -u); do
        [ "$needed" != "$layer" ] && [ -e "$OUT/libraries/libswift$needed.dylib" ] || continue
        case $layer/$needed in
            # Programs look for CGFloat in CoreGraphics, where it used to be.
            CoreGraphics/CoreFoundation) LINKS+=(-Xlinker "-reexport-lswift$needed") ;;
            *) LINKS+=(-Xlinker "-needed-lswift$needed") ;;
        esac
    done
    link_imports "$layer" "$folder"
}

# Preview declarations use their own module name. Link that module into our SwiftUI library.
build_preview_module() {
    local work=$1
    xcrun swiftc -target "$TARGET" -sdk "$SDK" -O -wmo -swift-version 5 -enable-library-evolution \
        -module-name DeveloperToolsSupport -parse-as-library -suppress-warnings -I "$OUT/modules" \
        -Xcc -isystem -Xcc "$OUT/shims" -Xfrontend -disable-availability-checking \
        -Xfrontend -disable-all-autolinking -emit-module \
        -emit-module-path "$OUT/modules/DeveloperToolsSupport.swiftmodule" -c -o "$work/preview.o" \
        "$HERE"/swiftui/developer_tools_support/*.swift || return
    OBJECTS+=("$work/preview.o")
}

build_layer() {
    local layer=$1 folder=$SOURCE/Darwin/$1 work=$OUT/work/$1
    [ -d "$folder" ] || folder=$(own_folder "$layer")
    local own=(-import-underlying-module)
    [ "$layer" = Darwin ] && folder=$SOURCE/Platform
    # Apple's side of Combine is not C, so there is nothing below it.
    case $layer in
        Combine) folder=$HERE/combine own=() ;;
        SwiftUI) folder=$HERE/swiftui own=(-package-name swiftui) ;;
        _*) folder=$HERE/swiftui/$(tr '[:upper:]' '[:lower:]' <<<"${layer:1}") own=() ;;
    esac
    rm -rf "$work"
    mkdir -p "$work"
    collect_swift "$layer" "$folder" "$work"
    compile_others "$layer" "$folder" "$work"
    if [ "$layer" = SwiftUI ]; then
        build_preview_module "$work" || return
        local sort_probe=$work/foundation_sort.swift
        printf '%s\n' 'import Foundation' 'let sort: Foundation.SortDescriptor<Int>? = nil' >"$sort_probe"
        if xcrun swiftc -target "$TARGET" -sdk "$SDK" -I "$OUT/modules" \
            -Xcc -isystem -Xcc "$OUT/shims" -Xfrontend -disable-availability-checking \
            -typecheck "$sort_probe" >"$work/foundation_sort.txt" 2>&1; then
            own+=(-D SWIFTUI_TYPED_FOUNDATION)
        fi
    fi
    collect_links "$layer" "$folder"
    xcrun swiftc -target "$TARGET" -sdk "$SDK" -O -wmo -swift-version 5 -enable-library-evolution \
        -module-name "$layer" "${own[@]}" -parse-as-library -suppress-warnings \
        -I "$OUT/modules" -Xcc -isystem -Xcc "$OUT/shims" -module-link-name "swift$layer" \
        -Xfrontend -disable-availability-checking -Xfrontend -disable-all-autolinking \
        -Xfrontend -disable-objc-attr-requires-foundation-module \
        -emit-module -emit-module-path "$OUT/modules/$layer.swiftmodule" \
        -c -o "$work/$layer.o" "${SWIFT_FILES[@]}"
    xcrun clang -target "$TARGET" -isysroot "$SDK" -dynamiclib -w -L "$CACHE/build/core/Core" -L "$OUT/libraries" \
        "${LINKS[@]}" -lobjc -lc++ -Wl,-install_name,"/usr/lib/swift/libswift$layer.dylib" \
        -Wl,-undefined,dynamic_lookup -Wl,-not_for_dyld_shared_cache \
        -o "$OUT/libraries/libswift$layer.dylib" "$work/$layer.o" "${OBJECTS[@]}"
}

shopt -s nullglob
mkdir -p "$OUT"/{modules,libraries,errors,work,shims}
prepare_shims
[ -e "$OUT/modules/_DarwinFoundation3.swiftmodule" ] || prepare_darwin_parts
[ $# -gt 0 ] || set -- "${ORDER[@]}"
for layer in "$@"; do
    echo "layer $layer" >&2
    # In the background, as `set -e` is ignored inside an `if`.
    (build_layer "$layer") 2>"$OUT/errors/$layer.txt" &
    if ! wait $!; then
        grep 'error:' "$OUT/errors/$layer.txt" >&2 || tail -5 "$OUT/errors/$layer.txt" >&2
        exit 1
    fi
done
