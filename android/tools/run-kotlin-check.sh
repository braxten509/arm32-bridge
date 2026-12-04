#!/bin/bash
# Runs one standalone Kotlin check on the PC's JVM using the Kotlin compiler
# already cached by Gradle (no separate kotlinc install needed).
# Used by check-picture-list.sh, check-resets.sh, and check-settings.sh.
# Arguments: <source.kt> <check.kt> <MainClassKt>
set -euo pipefail

source_file=$1
check_file=$2
main_class=$3

tools_folder="$(cd "$(dirname "$0")" && pwd)"
gradle_modules="$HOME/.gradle/caches/modules-2/files-2.1"

find_jar() {
    find "$gradle_modules/$1/$2/$3" -name "$2-$3.jar" | head -1
}

kotlin_group="org.jetbrains.kotlin"
kotlin_version="2.4.20"
stdlib_jar="$(find_jar "$kotlin_group" kotlin-stdlib "$kotlin_version")"
reflect_jar="$(find "$gradle_modules/$kotlin_group/kotlin-reflect" -name 'kotlin-reflect-*.jar' | sort | tail -1)"
compiler_classpath="$(find_jar "$kotlin_group" kotlin-compiler-embeddable "$kotlin_version")"
compiler_classpath="$compiler_classpath:$(find_jar "$kotlin_group" kotlin-daemon-embeddable "$kotlin_version")"
compiler_classpath="$compiler_classpath:$stdlib_jar"
compiler_classpath="$compiler_classpath:$(find_jar "$kotlin_group" kotlin-script-runtime "$kotlin_version")"
compiler_classpath="$compiler_classpath:$(find_jar "$kotlin_group" kotlin-build-tools-api "$kotlin_version")"
compiler_classpath="$compiler_classpath:$reflect_jar"
compiler_classpath="$compiler_classpath:$(find_jar org.jetbrains.kotlinx kotlinx-coroutines-core-jvm 1.8.0)"
compiler_classpath="$compiler_classpath:$(find_jar org.jetbrains annotations 23.0.0)"

work_folder="$(mktemp -d)"
trap 'rm -rf "$work_folder"' EXIT

java -cp "$compiler_classpath" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler \
    -no-stdlib -cp "$stdlib_jar" -d "$work_folder/check.jar" \
    "$tools_folder/$source_file" "$tools_folder/$check_file" 2>&1 | grep -v '^warning' || true

java -cp "$work_folder/check.jar:$stdlib_jar" "$main_class"
