#!/bin/bash
# Runs a game headless on an Android phone over adb, capturing frames and logs.
#
# Run by developers to test iPhone apps on real ARM64 hardware without a window. Uses
# ./build-phone.sh, adb, and the built ios-run binary on the device.
#
# Usage: run-phone.sh <App.app> [ios-run options...]
#
# Environment variables:
#  - ANDROID_SERIAL (target device), ADB (adb binary path), TIMEOUT (seconds, default 600),
#    TAIL (log lines shown, default 25);
#  - IOS_RUN_SECONDS, IOS_FRAME_EVERY, IOS_TAPS, IOS_SOUND=1 (save sound.wav instead of playing),
#    OUT (local folder for log and frames, default ~/.cache/ios-phone).
#
# Main parts, in order: building ios-run for Android, syncing the app bundle to
# /sdcard/Download/ios/<name>.app, running headless on the device, and pulling logs and frames back.
set -e
APP=$(realpath "$1"); shift
NAME=$(basename "$APP")
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
ADB=${ADB:-$HOME/Android/Sdk/platform-tools/adb}
OUT=${OUT:-$HOME/.cache/ios-phone}
REMOTE_APP=/sdcard/Download/ios/$NAME
WORK=/data/local/tmp/ios

(cd "$ROOT" && ./build-phone.sh -q -p gamebridge-ios --bin ios-run)
"$ADB" shell mkdir -p "$WORK" /sdcard/Download/ios
"$ADB" push -q "$ROOT/target/aarch64-linux-android/release/ios-run" "$WORK/ios-run"
"$ADB" push -q --sync "$APP" /sdcard/Download/ios/
"$ADB" shell rm -rf "$WORK/frames" "$WORK/ios-run.log" "$WORK/sound.wav"
SOUND=""
[ -n "${IOS_SOUND:-}" ] && SOUND="IOS_SOUND_FILE=$WORK/sound.wav"
set +e
timeout "${TIMEOUT:-600}" "$ADB" shell "cd $WORK && IOS_HOME=$WORK/home IOS_FRAMES_DIR=$WORK/frames \
  IOS_RUN_SECONDS=${IOS_RUN_SECONDS:-60} IOS_FRAME_EVERY=${IOS_FRAME_EVERY:-60} IOS_TAPS='${IOS_TAPS:-}' $SOUND \
  ./ios-run run $REMOTE_APP $* > ios-run.log 2>&1; echo exit \$?"
set -e
rm -rf "$OUT"
mkdir -p "$OUT"
"$ADB" pull -q "$WORK/ios-run.log" "$OUT/" || true
"$ADB" pull -q "$WORK/frames" "$OUT/" 2>/dev/null || true
[ -n "$SOUND" ] && "$ADB" pull -q "$WORK/sound.wav" "$OUT/" 2>/dev/null
grep -v -E 'OutPath|web request' "$OUT/ios-run.log" | tail -"${TAIL:-25}"
