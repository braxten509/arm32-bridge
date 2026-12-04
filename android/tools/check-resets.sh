#!/bin/bash
# Checks the phone app's game reset helper (GameResets.kt) on the PC JVM.
# Delegates compiler setup and execution to android/tools/run-kotlin-check.sh.
# Run directly with ./android/tools/check-resets.sh.
set -euo pipefail
tools_folder="$(cd "$(dirname "$0")" && pwd)"
exec "$tools_folder/run-kotlin-check.sh" \
    "../app/src/main/java/dev/braxten/gamebridge/GameResets.kt" \
    "ResetCheck.kt" \
    "ResetCheckKt"
