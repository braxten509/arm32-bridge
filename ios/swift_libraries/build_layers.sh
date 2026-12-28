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
SYSTEM=$CACHE/system/Sources
FOUNDATION=$CACHE/foundation/Sources
CORE=$CACHE/core
OUT=$CACHE/build/layers
SDK=$(xcrun -sdk iphoneos --show-sdk-path)
TARGET=arm64-apple-ios13.0
# Each comes after the ones it is built on.
ORDER=(Darwin ObjectiveC CoreFoundation Combine Dispatch System XPC Foundation CoreGraphics simd os QuartzCore
    Compression OSLog NaturalLanguage CryptoKit AppleArchive Accelerate
    CoreAudio CoreVideo CoreMedia Metal CoreImage UniformTypeIdentifiers CoreText Accessibility Symbols Spatial
    CoreTransferable DeveloperToolsSupport UIKit GLKit ModelIO MetalKit SpriteKit SceneKit
    AVFAudio VideoToolbox AVFoundation AVKit CoreMIDI CoreLocation CloudKit CoreData _CoreData_CloudKit
    SwiftData _SwiftData_CoreData GameplayKit MapKit MediaPlayer
    Photos ARKit Network CallKit CoreMotion Contacts StoreKit DataDetection PassKit AuthenticationServices
    GameController GameKit PhotosUI WebKit MusicKit WeatherKit ShazamKit Vision BackgroundAssets GroupActivities
    SwiftUI TouchController GameSave _SpriteKit_SwiftUI _SceneKit_SwiftUI _QuickLook_SwiftUI _SwiftData_SwiftUI
    ActivityKit AppIntents _AppIntents_SwiftUI _AppIntents_UIKit WidgetKit AlarmKit DeclaredAgeRange
    PermissionKit _PermissionKit_UIKit _PermissionKit_SwiftUI ImagePlayground Translation _Translation_SwiftUI
    FoundationModels TipKit Charts _StoreKit_SwiftUI _AVKit_SwiftUI _PhotosUI_SwiftUI _CoreLocation_SwiftUI
    _MapKit_SwiftUI _WebKit_SwiftUI _AuthenticationServices_SwiftUI _GameController_SwiftUI _PassKit_SwiftUI
    _CoreLocationUI_SwiftUI _CoreMotion_SwiftUI _DataDetection_SwiftUI _MusicKit_SwiftUI _GroupActivities_UIKit)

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
        find "$folder" -mindepth 2 -name '*.swift' ! -path '*_swiftui/*' ! -path '*_uikit/*' | sort
    elif [ "$layer" = System ]; then
        # swift-system's ring of waiting file calls is for Linux alone.
        find "$folder" -name '*.swift' ! -path '*/IORing/*' | sort
    else
        # The open Foundation has newer ones of these three.
        find "$folder" -maxdepth 1 -name '*.swift' ! -name msvcrt.swift ! -path '*/Foundation/JSONEncoder.swift' \
            ! -path '*/Foundation/PlistEncoder.swift' ! -path '*/Foundation/ContiguousBytes.swift' | sort
        [ "$layer" = Foundation ] && sed "s|^|$FOUNDATION/|" "$HERE/foundation/open_files.txt"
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
    local includes=(-I "$folder")
    # Not in the line above: the old bash of a Mac reads `local x=(*)` in its own way.
    sources=("$folder"/*.{mm,m,c})
    [ "$layer" = Combine ] && sources=("$COMBINE"/COpenCombineHelpers/*.cpp)
    if [ "$layer" = System ]; then
        sources=("$SYSTEM"/CSystem/shims.c)
        includes+=(-I "$SYSTEM/CSystem/include")
    fi
    OBJECTS=()
    for file in "${sources[@]}"; do
        local standard=()
        [[ $file = *.mm || $file = *.cpp ]] && standard=(-std=gnu++20)
        xcrun clang "${standard[@]}" -target "$TARGET" -isysroot "$SDK" -O2 -w -fno-objc-arc \
            -DSWIFT_OBJC_INTEROP=1 -DSWIFT_TARGET_LIBRARY_NAME="swift$layer" "${includes[@]}" \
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
    done < <(list_swift "$layer" "$folder" | tr '\n' '\0' | xargs -0 sed -n 's/^\(@[A-Za-z_()]* \)*import \([A-Za-z_]*\)$/\2/p' | sort -u)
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

# Graph value types keep their own module name in SwiftUI's exported signatures.
build_attribute_graph_module() {
    local work=$1
    xcrun swiftc -target "$TARGET" -sdk "$SDK" -O -wmo -swift-version 5 -enable-library-evolution \
        -module-name AttributeGraph -parse-as-library -I "$OUT/modules" \
        -Xfrontend -disable-all-autolinking -emit-module \
        -emit-module-path "$OUT/modules/AttributeGraph.swiftmodule" -c -o "$work/attribute_graph.o" \
        "$HERE/frameworks/attribute_graph/graph_values.swift" || return
    OBJECTS+=("$work/attribute_graph.o")
}

# Fills `own` with how the open Foundation is compiled together with the old layer.
prepare_foundation() {
    local parts=$CACHE/build/foundation markdown=$CACHE/markdown headers=$CACHE/icu/icuSources/include
    bash "$HERE/foundation/build_parts.sh" "$CACHE" || return
    # DATA_LEGACY_ABI keeps the byte calls that apps from before Swift 6 ask for.
    own+=(-package-name foundation -D FOUNDATION_LAYER -D DATA_LEGACY_ABI -I "$parts/modules"
        -enable-experimental-feature Lifetimes -enable-upcoming-feature InferSendableFromCaptures
        -Xcc "-fmodule-map-file=$headers/_foundation_unicode/module.modulemap" -Xcc -DU_DISABLE_RENAMING=1
        -Xcc "-fmodule-map-file=$markdown/src/include/module.modulemap"
        -Xcc "-fmodule-map-file=$markdown/extensions/include/module.modulemap"
        -Xcc -DCMARK_GFM_STATIC_DEFINE -Xcc -DCMARK_GFM_EXTENSIONS_STATIC_DEFINE)
    local folder
    for folder in "$headers" "$FOUNDATION/_FoundationCShims/include" "$markdown/src/include" "$markdown/extensions/include"; do
        own+=(-Xcc -I -Xcc "$folder")
    done
}

# Adds what the open Foundation stands on to OBJECTS and LINKS.
link_foundation() {
    local parts=$CACHE/build/foundation name
    OBJECTS+=("$parts"/objects/*.o "$parts"/markdown/*.o "$OUT/libraries/libswift_FoundationICU.dylib")
    for name in _StringProcessing Synchronization _Concurrency; do LINKS+=(-Xlinker "-needed-lswift$name"); done
    LINKS+=(-L "$CACHE/build/StringProcessing/_StringProcessing" -L "$CACHE/build/Synchronization"
        -L "$CACHE/build/core/Concurrency"
        "$(dirname "$(xcrun -f swiftc)")/../lib/swift/iphoneos/libswiftCompatibilityConcurrency.a")
}

build_layer() {
    local layer=$1 folder=$SOURCE/Darwin/$1 work=$OUT/work/$1
    [ -d "$folder" ] || folder=$(own_folder "$layer")
    local own=(-import-underlying-module)
    [ "$layer" = Darwin ] && folder=$SOURCE/Platform
    # Apple's side of Combine is not C, so there is nothing below it.
    case $layer in
        Combine) folder=$HERE/combine own=() ;;
        Foundation) prepare_foundation || return ;;
        # Its calls on raw bytes say how long what they lend out lasts.
        CryptoKit) own=(-enable-experimental-feature Lifetimes) ;;
        SwiftUI) folder=$HERE/swiftui own=(-package-name swiftui) ;;
        SwiftData) own=() ;;
        _SwiftData_CoreData) folder=$HERE/frameworks/swift_data_core_data own=() ;;
        # Kits written in Swift alone: there is no module of the same name below them.
        Charts | TipKit | FoundationModels) own=() ;;
        # Our own are whole; Swift 5.2's older ones would name the same things twice.
        Compression | NaturalLanguage | Accelerate | UIKit | CallKit | Contacts | CloudKit) folder=$(own_folder "$layer") ;;
        System)
            folder=$SYSTEM/System
            own=(-swift-version 6 -package-name swift-system -D SYSTEM_PACKAGE_DARWIN -I "$SYSTEM/CSystem/include"
                -enable-experimental-feature Lifetimes -enable-upcoming-feature MemberImportVisibility)
            local version
            for version in 0.0.1 0.0.2 0.0.3 1.1.0 1.1.1 1.2.0 1.2.1 1.3.0 1.3.1 1.3.2 1.4.0 1.7.0 1.9.0 199; do
                own+=(-enable-experimental-feature "AvailabilityMacro=System $version:iOS 8.0")
            done ;;
        # The keys of encrypted archives are CryptoKit's, so CryptoKit must come first in ORDER.
        AppleArchive) [ ! -e "$OUT/modules/CryptoKit.swiftmodule" ] || own+=(-D HAS_CRYPTO_KIT) ;;
        # These kits have no C side of their own.
        MusicKit | WeatherKit | GroupActivities) folder=$(own_folder "$layer") own=() ;;
        # XPC's RawSpan values need lifetime rules that are still being tried out.
        XPC) folder=$(own_folder "$layer") own+=(-enable-experimental-feature Lifetimes) ;;
        # What Swift adds where a program imports both.
        _CoreData_CloudKit) folder=$HERE/frameworks/core_data_cloud_kit own=() ;;
        # Apple's side of these two is all Swift.
        DeclaredAgeRange | PermissionKit) own=() ;;
        _PermissionKit_UIKit) folder=$HERE/frameworks/permission_kit_uikit own=() ;;
        _AppIntents_UIKit) folder=$HERE/frameworks/app_intents_uikit own=() ;;
        _*) folder=$HERE/swiftui/$(tr '[:upper:]' '[:lower:]' <<<"${layer:1}") own=() ;;
    esac
    rm -rf "$work"
    mkdir -p "$work"
    collect_swift "$layer" "$folder" "$work"
    compile_others "$layer" "$folder" "$work"
    if [ "$layer" = SwiftUI ]; then
        build_attribute_graph_module "$work" || return
        local sort_probe=$work/foundation_sort.swift
        printf '%s\n' 'import Foundation' 'let sort: Foundation.SortDescriptor<Int>? = nil' >"$sort_probe"
        if xcrun swiftc -target "$TARGET" -sdk "$SDK" -I "$OUT/modules" \
            -Xcc -isystem -Xcc "$OUT/shims" -Xfrontend -disable-availability-checking \
            -typecheck "$sort_probe" >"$work/foundation_sort.txt" 2>&1; then
            own+=(-D SWIFTUI_TYPED_FOUNDATION)
        fi
    fi
    collect_links "$layer" "$folder"
    [ "$layer" = Foundation ] && link_foundation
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
