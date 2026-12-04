#!/bin/bash
# Builds converter/assets/compat.dex from LegacyCompat.java.
#
# That is the Java provider that restores an old game's in-process targetSdkVersion when Game Bridge had to
# raise the manifest targetSdkVersion for modern Android. The converter carries it and adds it as the next
# classesN.dex when raising targetSdkVersion from < 24 to >= 24.
#
# Run it by hand after changing converter/java/dev/braxten/gamebridge/LegacyCompat.java; the result is checked
# in. It uses javac and the Android SDK's d8. Main parts, in order: compile the class, turn it into a dex file,
# copy the dex into the converter's assets.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
SDK=${ANDROID_HOME:-$HOME/Android/Sdk}
TOOLS=$SDK/build-tools/37.0.0
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
javac --release 8 -nowarn -cp "$SDK/platforms/android-36/android.jar" -d "$WORK/classes" \
    "$ROOT/converter/java/dev/braxten/gamebridge/LegacyCompat.java"
"$TOOLS/d8" --release --min-api 21 --lib "$SDK/platforms/android-36/android.jar" --output "$WORK" \
    "$WORK"/classes/dev/braxten/gamebridge/*.class
cp "$WORK/classes.dex" "$ROOT/converter/assets/compat.dex"
ls -la "$ROOT/converter/assets/compat.dex"
