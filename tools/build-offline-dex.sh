#!/bin/bash
# Builds converter/assets/offline.dex: Game Bridge's offline HTTP classes (offline/java).
#
# The classes are OfflineHttpClient (what the converter's fix 7 turns a game's DefaultHttpClient into),
# OfflineDirector and Offline (the bridge's answers, src/offline). The converter adds the dex file to an offline
# game as its next classesN.dex.
#
# Run it by hand after changing those classes; the result is checked in. It uses javac and the Android SDK's d8.
# Main parts, in order: compile the classes, turn them into a dex file, copy the dex into the converter's assets.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
TOOLS=$SDK/build-tools/37.0.0
PLATFORM=$SDK/platforms/android-36
CP="$PLATFORM/android.jar:$PLATFORM/optional/org.apache.http.legacy.jar"
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
mapfile -t sources < <(find "$ROOT/offline/java" -name '*.java')
javac --release 8 -nowarn -cp "$CP" -d "$WORK/classes" "${sources[@]}"
mapfile -t class_files < <(find "$WORK/classes" -name '*.class')
"$TOOLS/d8" --release --min-api 21 --lib "$PLATFORM/android.jar" --classpath "$PLATFORM/optional/org.apache.http.legacy.jar" \
    --output "$WORK" "${class_files[@]}"
cp "$WORK/classes.dex" "$ROOT/converter/assets/offline.dex"
ls -la "$ROOT/converter/assets/offline.dex"
