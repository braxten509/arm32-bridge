#!/bin/bash
# Compiles the made-up manifests in this folder into Android's binary form with aapt2.
#
# Used by hand when a made-up manifest (made-up-unity.xml, made-up-classic.xml) changes. The binary results
# (.axml files) are what the converter's manifest tests read. It uses the Android SDK's aapt2 and the android-34
# platform jar under $HOME/Android/Sdk, plus unzip.
#
# Main parts, in order: find aapt2, make a scratch folder, link each manifest into an APK, copy the compiled
# manifest out of it, then remove the scratch folder.
set -e
cd "$(dirname "$0")"
sdk_folder=$HOME/Android/Sdk
aapt2=$(find "$sdk_folder"/build-tools -name aapt2 | sort | tail -1)
platform_jar=$sdk_folder/platforms/android-34/android.jar
scratch=$(mktemp -d)
for name in made-up-unity made-up-classic; do
    "$aapt2" link --manifest "$name.xml" -I "$platform_jar" -o "$scratch/$name.apk"
    unzip -p "$scratch/$name.apk" AndroidManifest.xml >"$name.axml"
done
rm -r "$scratch"
