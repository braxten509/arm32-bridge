#!/bin/bash
# Builds the Game Bridge phone app (android/) and can install it.
#
# The bridge, the shared stand-in, the 64-bit frame helper, the two iPhone engines and the converter
# (apk-convert) go into the app's library folder, the licenses of everything in the app go into
# its assets, and so does the PC's debug signing key (so phone and PC conversions replace each other). Then Gradle builds the APK. With --install it is installed over ADB.
#
# The owner's build looks for its updates (Updates.kt) in the private project, with a key that may only read
# that project: UPDATES_KEY_FILE, made by the owner. Without the file the app finds no updates.
#
# --public is the build for other people: the PC's key is left out (the app makes its own key for games on each
# phone, in Android's key store), updates come from the public project, and the app is signed with Game Bridge's release key (tools/release-key.sh;
# password from KDE Wallet). It is copied to android/GameBridge-<version>.apk.
#
# Run by hand. It uses build-phone.sh, tools/build-iphone-launcher.sh and tools/standin/standin.c.
# Main parts, in order: read the options, build the libraries, pick the signing key, build the app.
#
# usage: tools/build-app.sh [--public] [--install]
set -euo pipefail
PUBLIC=0 INSTALL=0
for option in "$@"; do
    case $option in
        --public) PUBLIC=1 ;;
        --install) INSTALL=1 ;;
        *) echo "unknown option $option" >&2; exit 2 ;;
    esac
done
ROOT=$(cd "$(dirname "$0")/.." && pwd)
NDK=${NDK:-$HOME/Android/Sdk/ndk/30.0.16248370}
BIN=$NDK/toolchains/llvm/prebuilt/linux-x86_64/bin
LIBS=$ROOT/android/app/src/main/jniLibs/arm64-v8a
ASSETS=$ROOT/android/app/src/main/assets
UPDATES_KEY_FILE=${UPDATES_KEY_FILE:-$HOME/.config/secrets/game-bridge-updates-key}
mkdir -p "$LIBS" "$ASSETS"
# From before the app had one page with every license.
rm -f "$ASSETS/COPYING.libxml2" "$ASSETS/COPYING.swift"

echo "== bridge and converter"
(cd "$ROOT" && ./build-phone.sh -q --lib -p arm32-bridge && ./build-phone.sh -q -p apk-convert && ./build-phone.sh -q --lib -p gamebridge-pacer)
OUT=$ROOT/target/aarch64-linux-android/release
cp "$OUT/libarm32_bridge.so" "$LIBS/libarm32_bridge.so"
# The frame helper for 64-bit games: the converter copies it into each one, so it travels small.
"$BIN/llvm-strip" -o "$LIBS/libgamebridge_pacer.so" "$OUT/libgamebridge_pacer.so"
# Android only unpacks lib*.so files, so the converter program travels under that name.
"$BIN/llvm-strip" -o "$LIBS/libapkconvert.so" "$OUT/apk-convert"
# The two iPhone engines; the iPhone game screen loads the one a game needs. Swift's libraries (Apache 2.0)
# and Unicorn (GPL version 2 only) may not be shared in one program, so 64-bit games get an engine with the
# first and 32-bit (ARMv7) ones an engine with the second.
echo "== iPhone engines"
build_iphone_engine() { # FEATURE LIBRARY
    # The engine's parts are joined at the end (thin LTO), so a small function of a lower part is folded into its
    # callers above as if all were one part. Cargo only does that for a library of one kind.
    (cd "$ROOT" && CARGO_PROFILE_RELEASE_LTO=thin CARGO_COMMAND=rustc ./build-phone.sh -q --lib -p gamebridge-ios \
        --no-default-features --features "$1" --crate-type cdylib)
    "$BIN/llvm-strip" -o "$LIBS/$2" "$OUT/libgamebridge_ios.so"
}
build_iphone_engine swift_libraries libgamebridge_ios.so
build_iphone_engine games_32_bit libgamebridge_ios_32bit.so
# Each marks its part by a text it always holds: a setting Unicorn reads, and a name in Swift's list.
holds() { grep -qaF "$2" "$LIBS/$1"; }
UNICORN_TEXT="UC_IGNORE_REG_BREAK" SWIFT_TEXT="libswift_StringProcessing.dylib"
if holds libgamebridge_ios.so "$UNICORN_TEXT" || holds libgamebridge_ios_32bit.so "$SWIFT_TEXT"; then
    echo "An iPhone engine holds both Unicorn and Swift's libraries; it may not be shared." >&2
    exit 1
fi
holds libgamebridge_ios_32bit.so "$UNICORN_TEXT" || { echo "The 32-bit iPhone engine has no Unicorn." >&2; exit 1; }
holds libgamebridge_ios.so "$SWIFT_TEXT" || echo "note: built without Swift's libraries (ios/swift_libraries/README.md)"
# After the engines: their build fetches some of the sources that the license texts are in.
python3 "$ROOT/tools/collect_licenses.py" "$ASSETS/licenses.txt"

"$BIN/aarch64-linux-android30-clang" -O2 -shared -fPIC -Wl,--build-id=none -o "$LIBS/libstandin.so" \
    "$ROOT/tools/standin/standin.c" -llog -ldl
if [ $PUBLIC = 1 ]; then
    rm -f "$ASSETS/debug.keystore" "$ASSETS/update-source.txt"
    export GAMEBRIDGE_KEYSTORE=$HOME/dev/game-bridge-key/gamebridge-release.p12
    [ -f "$GAMEBRIDGE_KEYSTORE" ] || { echo "No release key; run tools/release-key.sh first." >&2; exit 1; }
    GAMEBRIDGE_KEY_PASSWORD=$(kwallet-query -f GameBridge -r release-key kdewallet)
    export GAMEBRIDGE_KEY_PASSWORD
else
    # A key left over in the shell must not sign the owner's build as the public one.
    unset GAMEBRIDGE_KEYSTORE GAMEBRIDGE_KEY_PASSWORD
    # The updates key only lies in the project while the app is being built.
    trap 'rm -f "$ASSETS/update-source.txt"' EXIT
    cp "$HOME/.android/debug.keystore" "$ASSETS/debug.keystore"
    echo "braxten509/arm32-bridge-private" >"$ASSETS/update-source.txt"
    chmod 600 "$ASSETS/update-source.txt"
    if [ -f "$UPDATES_KEY_FILE" ]; then
        cat "$UPDATES_KEY_FILE" >>"$ASSETS/update-source.txt"
    else
        echo "note: no updates key, so this build won't find updates"
    fi
fi

# The template of each iPhone game's own app (IphoneApps.kt).
"$ROOT/tools/build-iphone-launcher.sh"

echo "== app"
(cd "$ROOT/android" && ./gradlew -q assembleRelease)
APK=$ROOT/android/app/build/outputs/apk/release/app-release.apk
if [ $PUBLIC = 1 ]; then
    PRIVATE_FILES=$(unzip -Z1 "$APK" | grep -E 'update-source|debug\.keystore' || true)
    [ -z "$PRIVATE_FILES" ] || { echo "The public app holds the owner's keys; it may not be shared." >&2; exit 1; }
    VERSION=$(sed -n 's/.*versionName = "\(.*\)".*/\1/p' "$ROOT/android/app/build.gradle.kts")
    cp "$APK" "$ROOT/android/GameBridge-$VERSION.apk"
    APK=$ROOT/android/GameBridge-$VERSION.apk
fi
ls -la "$APK"
if [ $INSTALL = 1 ]; then
    adb install -r "$APK"
fi
