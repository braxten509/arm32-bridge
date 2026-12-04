#!/bin/bash
# Finds the Kotlin compiler jars in the Gradle cache (kotlinc itself is not installed).
#
# Used by tools/test-crushed-png.sh and tools/test-iphone-screen.sh, which load it with `source` and then run
# `java -cp "$COMPILER" org.jetbrains.kotlin.cli.jvm.K2JVMCompiler`. It sets two names for them: STDLIB (the
# Kotlin standard library jar) and COMPILER (the class path that runs the compiler).
#
# It needs the jars from an earlier Gradle build of android/ (Kotlin 2.4.20 and the annotations 23 jar).
# Main parts, in order: the jar finder, then the two class paths.
# shellcheck disable=SC2034
jars_folder=$HOME/.gradle/caches/modules-2/files-2.1
kotlin_version=2.4.20

# The jar for one group, name and version, found in the Gradle cache.
find_jar() { find "$jars_folder/$1" -name "$2-$3.jar" | head -1; }
# The first jar of a group and name (any version), leaving out source jars.
find_any_jar() { find "$jars_folder/$1" -name "$2" ! -name '*sources*' | head -1; }

STDLIB=$(find_jar org.jetbrains.kotlin kotlin-stdlib "$kotlin_version")
COMPILER=$(find_jar org.jetbrains.kotlin kotlin-compiler-embeddable "$kotlin_version")
COMPILER=$COMPILER:$(find_jar org.jetbrains.kotlin kotlin-daemon-embeddable "$kotlin_version")
COMPILER=$COMPILER:$STDLIB
COMPILER=$COMPILER:$(find_jar org.jetbrains.kotlin kotlin-script-runtime "$kotlin_version")
COMPILER=$COMPILER:$(find_jar org.jetbrains.kotlin kotlin-build-tools-api "$kotlin_version")
COMPILER=$COMPILER:$(find_any_jar org.jetbrains.kotlin/kotlin-reflect 'kotlin-reflect-*.jar')
COMPILER=$COMPILER:$(find_any_jar org.jetbrains.kotlinx/kotlinx-coroutines-core-jvm '*.jar')
COMPILER=$COMPILER:$(find_jar org.jetbrains annotations 23.0.0)
